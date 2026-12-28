//! The records behind [`crate::derivation`]: the grants for derived
//! objects, and the derivations of a manifest with their objects.

use std::collections::HashSet;

use ws_core::DerivationSigner;
use ws_protocol::Derivation;

use super::previews::HUB_ACCOUNT;
use super::*;
use crate::nodes::{Nodes, holder};

/// What the hub needs to store and attach what it derived.
pub(crate) struct Hub<'a> {
    pub(crate) pool: &'a PgPool,
    pub(crate) directory: &'a dyn KeyDirectory,
    pub(crate) accounts: &'a dyn AccountStanding,
    pub(crate) hosted: &'a HostedMedia,
    pub(crate) nodes: Option<&'a Nodes>,
}

/// How long the hub's own hold keeps what moderators can play: longer than a
/// transaction, and short, since the provider serves it meanwhile.
const COPY_LEASE_SECS: u64 = 60;

/// When [`Hub::attach`] records a derivation of an original of a manifest.
pub(crate) enum Attach<'a> {
    /// In place of an earlier one.
    Always,
    /// Only where there is none. So a registration that read what the scan
    /// stored takes nothing away from a job that ended since.
    First,
    /// In place of an earlier one, unless no post shows the manifest any more
    /// and only a case needs it.
    Shown(&'a dyn ManifestUsers),
}

impl Hub<'_> {
    /// Signs a grant for the hub's own upload of `entry`, derived from the
    /// original `source`, charged to `account`, and records that origin, by
    /// which a delisting of the original finds the object. The device key the
    /// grant names is the hub grant key: no device asked for it.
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
        source: &ContentId,
        entry: &ObjectEntry,
    ) -> Result<Vec<u8>, Failure> {
        refuse_delisted(self.pool, &[*source, entry.id()]).await?;
        check_room(self.hosted, account, entry.id(), entry.size()).await?;
        let mut tx = begin(self.pool).await?;
        lock_standing(&mut tx, self.accounts, &account).await?;
        let issued_at = self.directory.hub_clock(&mut tx).await?;
        sqlx::query(
            "INSERT INTO media.derived_objects (source, content_id) VALUES ($1, $2)
             ON CONFLICT DO NOTHING",
        )
        .bind(&source.to_bytes()[..])
        .bind(&entry.id().to_bytes()[..])
        .execute(&mut *tx)
        .await?;
        let provider = self.hosted.storage.provider_id();
        record_at_provider(&mut tx, &provider, &[entry.id()]).await?;
        tx.commit().await?;
        let object = (entry.id(), entry.size(), entry.media_type());
        let grant = sign_grant(
            self.hosted,
            provider,
            account,
            self.hosted.grant_key.key_id(),
            object,
            issued_at,
        )?;
        Ok(grant.envelope)
    }

    /// Leases `objects` with the manifest `manifest_id`, signs the derivation
    /// that says the hub made them from its original `source`, and records
    /// both as `when` says.
    ///
    /// Every object must be one [`Self::grant_derived`] recorded for `source`.
    /// Then a delisting of the original that commits meanwhile finds them all,
    /// and one that committed before is refused here.
    ///
    /// The lease runs to a story's expiry time, or for one term but no shorter
    /// than the lease the manifest has, so the retain until the hub recorded
    /// for the manifest holds for these objects too. The provider applies it
    /// only if every object is present. A failure after it leaves the holds a
    /// failed registration leaves, see "The receipt time" in the module docs.
    ///
    /// For a manifest at a node the hub first sends the objects there, and
    /// leases them while it holds no lock and no connection. What
    /// [`for_moderators`] names of them stays at the hosted provider too: the
    /// hub's own short hold keeps it until the rows do ([`renewed_objects`]), and
    /// then the provider serves it to nobody. Without that copy nothing is
    /// recorded.
    pub(crate) async fn attach(
        &self,
        signer: &dyn DerivationSigner,
        manifest_id: &ContentId,
        source: &ContentId,
        objects: Vec<ObjectEntry>,
        when: Attach<'_>,
    ) -> Result<(), Failure> {
        let node = holder(self.nodes, self.pool, manifest_id, false).await?;
        if let Some(node) = &node {
            self.bring(node, manifest_id, &objects).await?;
        }
        let id = &manifest_id.to_bytes()[..];
        let mut tx = begin(self.pool).await?;
        lock_manifest(&mut tx, manifest_id).await?;
        let found = row(&mut tx, manifest_id).await?.ok_or_else(not_served)?;
        lock_standing(&mut tx, self.accounts, &found.account).await?;
        lock_holds_shared(&mut tx, &found.account).await?;
        if node.is_some() {
            // Nobody ends the hub's own hold on a copy before this commits.
            lock_holds_shared(&mut tx, &HUB_ACCOUNT).await?;
        }
        let standing = standing(&mut tx, self.directory, found.signer).await?;
        let now = self.directory.peek_hub_clock(&mut tx).await?;
        if !standing.is_some_and(|record| found.receipt().is_live(record.revoked_at, now)) {
            let _ = self.directory.hub_clock_at_least(&mut tx, now).await?;
            tx.commit().await?;
            return Err(not_served());
        }
        if let Attach::Shown(users) = when {
            let needed = users.manifest_use(&mut tx, manifest_id).await?;
            if matches!(needed, ManifestUse::Withheld | ManifestUse::Kept) {
                return Err(not_served());
            }
        }
        let original: Option<(i64, bool, bool)> = sqlx::query_as(
        "SELECT l.retain_until, o.derivation IS NOT NULL, l.kept FROM media.leases l JOIN media.manifest_objects o USING (manifest_id)
         WHERE o.manifest_id = $1 AND o.content_id = $2 AND o.role = $3 AND o.source IS NULL",
    )
    .bind(id)
    .bind(&source.to_bytes()[..])
    .bind(i16::from(ObjectRole::Original.code()))
    .fetch_optional(&mut *tx)
    .await?;
        let (retain_until, derived, kept) = original.ok_or(Failure::Internal(
            "the source of a derivation is no original of the manifest",
        ))?;
        if kept {
            return Err(not_served());
        }
        if derived && matches!(when, Attach::First) {
            return Ok(());
        }
        let retain_until = time(retain_until)?;
        let ids: Vec<ContentId> = objects.iter().map(ObjectEntry::id).collect();
        self.check_origin(&mut tx, source, &objects, &ids).await?;
        signer.check_signing(now).map_err(|why| {
            error!(why, "media: the hub media key may not sign a derivation");
            Failure::Internal("the hub media key may not sign now")
        })?;
        let signed = Derivation::new(*manifest_id, *source, now, objects.clone())
            .and_then(|derivation| signer.sign_derivation(&derivation))
            .map_err(|_| Failure::Internal("signing a derivation failed"))?;

        let until = found.expires_at.unwrap_or_else(|| {
            retain_until.max(now.saturating_add(self.hosted.limits.lease_term_secs))
        });
        let (copies, until, apply) = match &node {
            None => (Vec::new(), until, Apply::IfAllPresent),
            // Takes up again what only another manifest's rows still keep.
            Some(_) => (
                for_moderators(&objects),
                now.saturating_add(COPY_LEASE_SECS),
                Apply::Always,
            ),
        };
        let terms = (self.hosted.provider_id(), now, until);
        let (whose, here) = match &node {
            None => (&found.account, &ids),
            Some(_) => (&HUB_ACCOUNT, &copies),
        };
        let lease = sign_lease(self.hosted, whose, manifest_id, terms, here)?;
        let refused = match deliver(self.hosted, &lease, now, apply).await {
            Ok(absent) if absent.is_empty() => None,
            Ok(absent) => Some(not_stored(absent)),
            Err(failure) => Some(failure),
        };
        let _ = self.directory.hub_clock_at_least(&mut tx, now).await?;
        if let Some(failure) = refused {
            tx.commit().await?;
            self.end_copies(copies).await?;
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
        let sizes = objects.iter().map(|entry| text::u64_to_db(entry.size()));
        let types = objects.iter().map(|entry| entry.media_type().code().into());
        let roles = objects.iter().map(|entry| entry.role().code().into());
        sqlx::query(
            "INSERT INTO media.manifest_objects (manifest_id, position, content_id, size,
                                             media_type, role, source, for_moderators)
         SELECT $1, last.position + new.n, new.id, new.size, new.media_type, new.role, $2,
                new.id = ANY($7)
         FROM (SELECT max(position) AS position FROM media.manifest_objects
               WHERE manifest_id = $1) AS last,
              UNNEST($3::bytea[], $4::bigint[], $5::integer[], $6::smallint[])
              WITH ORDINALITY AS new (id, size, media_type, role, n)",
        )
        .bind(id)
        .bind(&source.to_bytes()[..])
        .bind(db_ids(&ids))
        .bind(sizes.collect::<Result<Vec<i64>, Failure>>()?)
        .bind(types.collect::<Vec<i32>>())
        .bind(roles.collect::<Vec<i16>>())
        .bind(db_ids(&copies))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.end_copies(copies).await
    }

    /// Ends the hub's own hold on what moderators can play, once the rows that
    /// keep it are there: the provider serves it to nobody then. A call that was
    /// cut off leaves the hold for [`COPY_LEASE_SECS`].
    async fn end_copies(&self, copies: Vec<ContentId>) -> Result<(), Failure> {
        for copy in copies {
            end_hold(self.pool, HUB_ACCOUNT, copy).await?;
        }
        Ok(())
    }

    /// Leases `objects`, derived for `manifest_id`, at its `node`, for as long
    /// as [`Self::attach`] says, and sends those the node lacks.
    async fn bring(
        &self,
        node: &Node,
        manifest_id: &ContentId,
        objects: &[ObjectEntry],
    ) -> Result<(), Failure> {
        let ids: Vec<ContentId> = objects.iter().map(ObjectEntry::id).collect();
        let mut sent = false;
        loop {
            let mut conn = self.pool.acquire().await?;
            let row: Option<(Vec<u8>, Option<i64>, i64)> = sqlx::query_as(
                "SELECT m.account, m.expires_at, l.retain_until
                 FROM media.manifests m JOIN media.leases l USING (manifest_id)
                 WHERE manifest_id = $1 AND m.envelope IS NOT NULL AND NOT l.kept",
            )
            .bind(&manifest_id.to_bytes()[..])
            .fetch_optional(&mut *conn)
            .await?;
            let now = self.directory.peek_hub_clock(&mut conn).await?;
            drop(conn);
            let Some((account, expires_at, retain_until)) = row else {
                // It was deleted or taken down meanwhile.
                return Err(not_served());
            };
            let account = text::account_from_db(&account)?;
            let term = now.saturating_add(self.hosted.limits.lease_term_secs);
            let until = match expires_at {
                Some(end) => time(end)?,
                None => time(retain_until)?.max(term),
            };
            let terms = (node.provider, now, until);
            let lease = sign_lease(self.hosted, &account, manifest_id, terms, &ids)?;
            let absent = node.deliver(&self.hosted.grant_key, &lease, now).await?;
            if absent.is_empty() {
                return Ok(());
            }
            if sent {
                return Err(not_stored(absent));
            }
            self.send(node, account, objects, &absent).await?;
            sent = true;
        }
    }

    /// Refuses `objects`, whose content ids are `ids`, unless each was stored
    /// as derived from `source`, names no location, and neither it nor
    /// `source` is delisted.
    async fn check_origin(
        &self,
        conn: &mut PgConnection,
        source: &ContentId,
        objects: &[ObjectEntry],
        ids: &[ContentId],
    ) -> Result<(), Failure> {
        if objects.iter().any(|entry| !entry.locations().is_empty()) {
            return Err(Failure::Internal("a derived object names a location"));
        }
        let mut named = ids.to_vec();
        named.push(*source);
        refuse_delisted(&mut *conn, &named).await?;
        let stored: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT content_id FROM media.derived_objects
             WHERE source = $1 AND content_id = ANY($2)",
        )
        .bind(&source.to_bytes()[..])
        .bind(db_ids(ids))
        .fetch_all(conn)
        .await?;
        let stored: HashSet<Vec<u8>> = stored.into_iter().collect();
        let absent: Vec<ContentId> = ids
            .iter()
            .filter(|id| !stored.contains(&id.to_bytes()[..]))
            .copied()
            .collect();
        if absent.is_empty() {
            return Ok(());
        }
        Err(not_stored(absent))
    }
}

fn not_served() -> Failure {
    Failure::refuse(
        Code::ManifestNotFound,
        "The hub serves no manifest with this id.",
    )
}

/// What the hub keeps of `objects`, the versions of a video or a sound at a
/// node, for moderators: the version with the fewest bytes, and the playlist
/// of all versions. Each version ends with its own playlist.
fn for_moderators(objects: &[ObjectEntry]) -> Vec<ContentId> {
    let Some((versions, rest)) = objects.split_last() else {
        return Vec::new();
    };
    let smallest = rest
        .split_inclusive(|entry| entry.role() == ObjectRole::HlsPlaylist)
        .min_by_key(|version| version.iter().map(ObjectEntry::size).sum::<u64>());
    let smallest = smallest.unwrap_or_default().iter();
    smallest.chain([versions]).map(ObjectEntry::id).collect()
}

fn not_stored(absent: Vec<ContentId>) -> Failure {
    Failure::about(
        Code::ObjectsMissing,
        "The hosted provider does not hold these derived objects. Store them again.",
        absent,
    )
}

pub(super) fn db_ids(ids: &[ContentId]) -> Vec<Vec<u8>> {
    ids.iter().map(|id| id.to_bytes().to_vec()).collect()
}

/// Refuses if one of `objects` is on the hub's delist list, or was derived
/// from an original on it.
pub(super) async fn refuse_delisted(
    db: impl sqlx::PgExecutor<'_>,
    objects: &[ContentId],
) -> Result<(), Failure> {
    let delisted: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM media.delisted WHERE content_id = ANY($1))
             OR EXISTS (SELECT 1 FROM media.derived_objects o
                        JOIN media.delisted d ON d.content_id = o.source
                        WHERE o.content_id = ANY($1))",
    )
    .bind(db_ids(objects))
    .fetch_one(db)
    .await?;
    if delisted {
        return Err(Failure::refuse(
            Code::Delisted,
            "The hub delisted this object and does not take it.",
        ));
    }
    Ok(())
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
    /// Those of a file of sound, unless the hub has none or delisted it.
    pub(crate) peaks: Option<Vec<u8>>,
}

/// The derivations of `manifest_id`, whose own objects are `originals`, in
/// their order.
pub(super) async fn served(
    conn: &mut PgConnection,
    manifest_id: &ContentId,
    originals: &[ObjectRow],
) -> Result<Vec<ServedDerivation>, Failure> {
    let mut derivations = Vec::new();
    let mut delisted_sources = Vec::new();
    for (source, .., delisted, envelope) in originals {
        let Some(envelope) = envelope else {
            continue;
        };
        if *delisted {
            delisted_sources.push(source.clone());
        }
        derivations.push(ServedDerivation {
            source: text::content_id_from_db(source)?,
            envelope: envelope.clone(),
            provider_id: None,
            lost: Vec::new(),
            delisted: Vec::new(),
            peaks: None,
        });
    }
    if derivations.is_empty() {
        return Ok(derivations);
    }
    let rows: Vec<(Vec<u8>, Vec<u8>, bool, bool)> = sqlx::query_as(
        "SELECT source, content_id, lost, delisted FROM (
             SELECT o.source, o.content_id, o.position, o.lost_at IS NOT NULL AS lost,
                    d.content_id IS NOT NULL OR o.source = ANY($2) AS delisted
             FROM media.manifest_objects o LEFT JOIN media.delisted d USING (content_id)
             WHERE o.manifest_id = $1 AND o.source IS NOT NULL
         ) AS derived WHERE lost OR delisted ORDER BY position",
    )
    .bind(&manifest_id.to_bytes()[..])
    .bind(delisted_sources)
    .fetch_all(&mut *conn)
    .await?;
    for (source, id, lost, delisted) in rows {
        let source = text::content_id_from_db(&source)?;
        let id = text::content_id_from_db(&id)?;
        let Some(derivation) = derivations.iter_mut().find(|d| d.source == source) else {
            continue;
        };
        if lost {
            derivation.lost.push(id);
        }
        if delisted {
            derivation.delisted.push(id);
        }
    }
    let sources: Vec<ContentId> = derivations.iter().map(|d| d.source).collect();
    let peaks: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT content_id, peaks FROM media.video_scans v
         WHERE content_id = ANY($1) AND peaks IS NOT NULL AND NOT EXISTS
             (SELECT 1 FROM media.delisted d WHERE d.content_id = v.content_id)
         ORDER BY queued_at",
    )
    .bind(db_ids(&sources))
    .fetch_all(conn)
    .await?;
    for (source, peaks) in peaks {
        let source = text::content_id_from_db(&source)?;
        if let Some(derivation) = derivations.iter_mut().find(|d| d.source == source) {
            derivation.peaks = Some(peaks);
        }
    }
    Ok(derivations)
}
