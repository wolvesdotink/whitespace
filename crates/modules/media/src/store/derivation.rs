//! The records behind [`crate::derivation`]: the grants for derived
//! objects, and the derivations of a manifest with their objects.

use ws_core::DerivationSigner;
use ws_protocol::Derivation;

use super::*;

/// What the hub needs to store and attach what it derived.
pub(crate) struct Hub<'a> {
    pub(crate) pool: &'a PgPool,
    pub(crate) directory: &'a dyn KeyDirectory,
    pub(crate) accounts: &'a dyn AccountStanding,
    pub(crate) hosted: &'a HostedMedia,
}

impl Hub<'_> {
    /// Signs a grant for the hub's own upload of the derived object `entry`,
    /// charged to `account`. The device key it names is the hub grant key: no
    /// device asked for it.
    ///
    /// The grant has no row in `media.grants`, which the erasure of an account
    /// revokes grants from. It needs none: the grant never leaves the process,
    /// the account was not deleted when it was signed, and it expires well
    /// within the 4200 seconds for which the provider refuses every upload of
    /// an account the hub ended. An upload that already runs then is in the
    /// provider's own grant records.
    pub(crate) async fn grant_derived(
        &self,
        account: AccountId,
        entry: &ObjectEntry,
    ) -> Result<Vec<u8>, Failure> {
        check_room(self.hosted, account, entry.id(), entry.size()).await?;
        let mut tx = begin(self.pool).await?;
        lock_standing(&mut tx, self.accounts, &account).await?;
        let issued_at = self.directory.hub_clock(&mut tx).await?;
        tx.commit().await?;
        let object = (entry.id(), entry.size(), entry.media_type());
        let grant = sign_grant(
            self.hosted,
            account,
            self.hosted.grant_key.key_id(),
            object,
            issued_at,
        )?;
        Ok(grant.envelope)
    }

    /// Leases `objects` with the manifest `manifest_id`, signs the derivation
    /// that says the hub made them from its original `source`, and records
    /// both in place of an earlier derivation of that original.
    ///
    /// The lease runs to a story's expiry time, or for one term but no shorter
    /// than the lease the manifest has, so the retain until the hub recorded
    /// for the manifest holds for these objects too. The provider applies it
    /// only if every object is present. A failure after it leaves the holds a
    /// failed registration leaves, see "The receipt time" in the module docs.
    pub(crate) async fn attach(
        &self,
        signer: &dyn DerivationSigner,
        manifest_id: &ContentId,
        source: &ContentId,
        objects: Vec<ObjectEntry>,
    ) -> Result<(), Failure> {
        let not_served = || {
            Failure::refuse(
                Code::ManifestNotFound,
                "The hub serves no manifest with this id.",
            )
        };
        let id = &manifest_id.to_bytes()[..];
        let mut tx = begin(self.pool).await?;
        lock_manifest(&mut tx, manifest_id).await?;
        let found = row(&mut tx, manifest_id).await?.ok_or_else(not_served)?;
        lock_standing(&mut tx, self.accounts, &found.account).await?;
        let standing = standing(&mut tx, self.directory, found.signer).await?;
        let now = self.directory.peek_hub_clock(&mut tx).await?;
        if !standing.is_some_and(|record| found.receipt().is_live(record.revoked_at, now)) {
            let _ = self.directory.hub_clock_at_least(&mut tx, now).await?;
            tx.commit().await?;
            return Err(not_served());
        }
        let retain_until: Option<i64> = sqlx::query_scalar(
        "SELECT l.retain_until FROM media.leases l JOIN media.manifest_objects o USING (manifest_id)
         WHERE o.manifest_id = $1 AND o.content_id = $2 AND o.role = $3 AND o.source IS NULL",
    )
    .bind(id)
    .bind(&source.to_bytes()[..])
    .bind(i16::from(ObjectRole::Original.code()))
    .fetch_optional(&mut *tx)
    .await?;
        let retain_until = time(retain_until.ok_or(Failure::Internal(
            "the source of a derivation is no original of the manifest",
        ))?)?;
        signer.check_signing(now).map_err(|why| {
            error!(why, "media: the hub media key may not sign a derivation");
            Failure::Internal("the hub media key may not sign now")
        })?;
        let signed = Derivation::new(*manifest_id, *source, now, objects.clone())
            .and_then(|derivation| signer.sign_derivation(&derivation))
            .map_err(|_| Failure::Internal("signing a derivation failed"))?;

        let ids: Vec<ContentId> = objects.iter().map(ObjectEntry::id).collect();
        let until = found.expires_at.unwrap_or_else(|| {
            retain_until.max(now.saturating_add(self.hosted.limits.lease_term_secs))
        });
        let lease = sign_lease(self.hosted, &found.account, manifest_id, now, until, &ids)?;
        let refused = match deliver(self.hosted, &lease, now, Apply::IfAllPresent).await {
            Ok(absent) if absent.is_empty() => None,
            Ok(absent) => Some(Failure::about(
                Code::ObjectsMissing,
                "The hosted provider does not hold these derived objects. Store them again.",
                absent,
            )),
            Err(failure) => Some(failure),
        };
        let _ = self.directory.hub_clock_at_least(&mut tx, now).await?;
        if let Some(failure) = refused {
            tx.commit().await?;
            return Err(failure);
        }
        sqlx::query("DELETE FROM media.manifest_objects WHERE manifest_id = $1 AND source = $2")
            .bind(id)
            .bind(&source.to_bytes()[..])
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "UPDATE media.manifest_objects SET derivation = $3
         WHERE manifest_id = $1 AND content_id = $2 AND source IS NULL",
        )
        .bind(id)
        .bind(&source.to_bytes()[..])
        .bind(signed.as_bytes())
        .execute(&mut *tx)
        .await?;
        let ids: Vec<Vec<u8>> = ids.iter().map(|id| id.to_bytes().to_vec()).collect();
        let sizes = objects.iter().map(|entry| text::u64_to_db(entry.size()));
        let types = objects.iter().map(|entry| entry.media_type().code().into());
        let roles = objects.iter().map(|entry| entry.role().code().into());
        sqlx::query(
            "INSERT INTO media.manifest_objects (manifest_id, position, content_id, size,
                                             media_type, role, source)
         SELECT $1, last.position + new.n, new.id, new.size, new.media_type, new.role, $2
         FROM (SELECT max(position) AS position FROM media.manifest_objects
               WHERE manifest_id = $1) AS last,
              UNNEST($3::bytea[], $4::bigint[], $5::integer[], $6::smallint[])
              WITH ORDINALITY AS new (id, size, media_type, role, n)",
        )
        .bind(id)
        .bind(&source.to_bytes()[..])
        .bind(ids)
        .bind(sizes.collect::<Result<Vec<i64>, Failure>>()?)
        .bind(types.collect::<Vec<i32>>())
        .bind(roles.collect::<Vec<i16>>())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }
}

/// A derivation of a served manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ServedDerivation {
    pub(crate) source: ContentId,
    pub(crate) envelope: Vec<u8>,
    /// The provider that serves its objects, or `None` while the hub names
    /// no location for them, as [`ServedObject::unconfirmed`].
    pub(crate) provider_id: Option<ws_protocol::ProviderId>,
    /// Its objects that the latest acknowledgement reported absent.
    pub(crate) lost: Vec<ContentId>,
    /// Its objects that the hub delisted, by themselves or by the source.
    pub(crate) delisted: Vec<ContentId>,
}

/// The derivations of `manifest_id`, whose own objects are `originals`, in
/// their order.
pub(super) async fn served(
    conn: &mut PgConnection,
    manifest_id: &ContentId,
    originals: &[ObjectRow],
) -> Result<Vec<ServedDerivation>, Failure> {
    let mut derivations = Vec::new();
    for (source, .., envelope) in originals {
        let Some(envelope) = envelope else {
            continue;
        };
        let rows: Vec<(Vec<u8>, bool, bool)> = sqlx::query_as(
            "SELECT content_id, lost, delisted FROM (
                 SELECT o.content_id, o.position, o.lost_at IS NOT NULL AS lost,
                        EXISTS (SELECT 1 FROM media.delisted d
                                WHERE d.content_id IN (o.content_id, o.source)) AS delisted
                 FROM media.manifest_objects o WHERE o.manifest_id = $1 AND o.source = $2
             ) AS derived WHERE lost OR delisted ORDER BY position",
        )
        .bind(&manifest_id.to_bytes()[..])
        .bind(source)
        .fetch_all(&mut *conn)
        .await?;
        let mut derivation = ServedDerivation {
            source: text::content_id_from_db(source)?,
            envelope: envelope.clone(),
            provider_id: None,
            lost: Vec::new(),
            delisted: Vec::new(),
        };
        for (id, lost, delisted) in rows {
            let id = text::content_id_from_db(&id)?;
            if lost {
                derivation.lost.push(id);
            }
            if delisted {
                derivation.delisted.push(id);
            }
        }
        derivations.push(derivation);
    }
    Ok(derivations)
}
