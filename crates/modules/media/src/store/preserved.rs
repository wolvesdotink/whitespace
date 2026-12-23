//! The bytes that a removal as terrorist content keeps, for the case that
//! removed it: the module that decides says for how long
//! ([`ws_core::MediaDelisting::keep_media`]).
//!
//! A row names an object at the hosted provider, which deletes no bytes that
//! [`renewed_objects`] names and serves none that no account holds. It does not
//! depend on the manifest, which goes with its account. An object at somebody's
//! own node has a row too, with no bytes behind it.

use super::*;

/// An object the hub keeps for a case, or would if it held the bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preserved {
    /// The object.
    pub content_id: ContentId,
    /// The image at a storage node that this is the hub's preview of.
    pub preview_of: Option<ContentId>,
}

/// For [`ws_core::MediaDelisting::keep_media`].
pub(crate) async fn keep(
    conn: &mut PgConnection,
    users: &dyn ManifestUsers,
    content_id: &ContentId,
    case_id: [u8; 16],
) -> Result<(), Failure> {
    let Some(manifest) = users.content_manifest(conn, content_id).await? else {
        return Ok(());
    };
    sqlx::query(
        "INSERT INTO media.preserved (case_id, content_id, preview_of)
         SELECT $1, content_id, NULL FROM media.manifest_objects WHERE manifest_id = $2
         UNION SELECT $1, p.content_id, p.original FROM media.previews p
               JOIN media.manifest_objects o ON o.content_id = p.original WHERE o.manifest_id = $2
         ON CONFLICT DO NOTHING",
    )
    .bind(&case_id[..])
    .bind(&manifest.to_bytes()[..])
    .execute(conn)
    .await?;
    Ok(())
}

/// For [`ws_core::MediaDelisting::release_media`]. The sweep of the provider
/// deletes the bytes that nothing else needs. Those of a delisted object may
/// be under a lease that somebody else's manifest renews, so [`tell_provider`]
/// tells the provider of it again. Locks them by content id, so that two
/// releases never wait for each other.
pub(crate) async fn release(conn: &mut PgConnection, case_id: [u8; 16]) -> Result<(), Failure> {
    sqlx::query(
        "WITH gone AS (DELETE FROM media.preserved WHERE case_id = $1 RETURNING content_id),
              locked AS (SELECT content_id FROM media.delisted
                         WHERE content_id IN (SELECT content_id FROM gone)
                         ORDER BY content_id FOR UPDATE)
         UPDATE media.delisted SET provider_told = false
         WHERE content_id IN (SELECT content_id FROM locked)",
    )
    .bind(&case_id[..])
    .execute(conn)
    .await?;
    Ok(())
}

/// What the hub keeps for the case `case_id`, by content id.
///
/// # Errors
///
/// The database error.
pub async fn preserved(pool: &PgPool, case_id: [u8; 16]) -> Result<Vec<Preserved>, sqlx::Error> {
    let rows: Vec<(Vec<u8>, Option<Vec<u8>>)> = sqlx::query_as(
        "SELECT content_id, preview_of FROM media.preserved WHERE case_id = $1 ORDER BY content_id",
    )
    .bind(&case_id[..])
    .fetch_all(pool)
    .await?;
    let id = |bytes: &[u8]| {
        ContentId::from_bytes(bytes).map_err(|error| sqlx::Error::Decode(Box::new(error)))
    };
    rows.iter()
        .map(|(content_id, preview_of)| {
            Ok(Preserved {
                content_id: id(content_id)?,
                preview_of: preview_of.as_deref().map(id).transpose()?,
            })
        })
        .collect()
}
