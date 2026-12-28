//! A registration whose objects are at the node the account uploads to. See
//! "Publishing with a node" in `docs/decisions/0005-connect-a-node.md`.
//!
//! In order:
//!
//! 1. In a job that outlives the request ([`gather`]): fetches, verifies and
//!    scans every photo, keeps its preview, and delivers a lease of
//!    [`FIRST_LEASE_SECS`]. Over HTTP a lease applies to absent objects too, so
//!    this one shows cheaply whether the node holds them all. A video or a file
//!    of sound waits at the hosted provider, where the hub scans it as anybody's,
//!    and the hub sends it now ([`Hub::send`]).
//! 2. In the request: delivers the lease for the intended retention.
//! 3. In one transaction, with the locks of a registration at the hosted
//!    provider: checks that the node is still the account's and not suspended,
//!    verifies the manifest again, makes the previews wait for it, and records
//!    it.
//!
//! What a player streams of a video follows after that, in a job too, see
//! [`Hub::attach`]. No post shows the manifest before.
//!
//! No lock and no connection is held while the node answers. A refusal after
//! step 2 leaves the holds of that lease at the person's own node.

use std::collections::BTreeMap;

use axum::body::Bytes;
use tokio::sync::mpsc;
use ws_fetch::Pieces;
use ws_storage::ByteRange;
use ws_transcode_http::Transcoders;

use super::previews;
use super::*;
use crate::nodes::silent;

/// How long the first lease keeps the objects.
pub(super) const FIRST_LEASE_SECS: u64 = 3600;

/// Step 1.
pub(crate) async fn gather(
    hub: &Hub<'_>,
    node: &Node,
    manifest: &Manifest,
    manifest_id: &ContentId,
) -> Result<(), Failure> {
    let objects: Vec<ContentId> = manifest.objects().iter().map(ObjectEntry::id).collect();
    derivation::refuse_delisted(hub.pool, &objects).await?;
    let (account, story) = (manifest.account(), manifest.expires_at().is_some());
    scan_objects(hub, Some(node), account, manifest).await?;
    hub.check_videos(account, story, &videos_of(manifest))
        .await?;
    let first = || lease(hub, node, manifest, manifest_id, FIRST_LEASE_SECS);
    let absent = absent(first().await)?;
    if !absent.is_empty() {
        hub.send(node, account, manifest.objects(), &absent).await?;
        first().await?;
    }
    Ok(())
}

/// The objects that a lease at a node found absent there.
pub(super) fn absent<T>(leased: Result<T, Failure>) -> Result<Vec<ContentId>, Failure> {
    match leased {
        Ok(_) => Ok(Vec::new()),
        Err(Failure::Refused {
            code: Code::ObjectsMissing,
            objects,
            ..
        }) => Ok(objects),
        Err(failure) => Err(failure),
    }
}

/// How much of a file on its way to a node is read at once.
const PIECE: u64 = 1 << 20;

impl Hub<'_> {
    /// Sends `node` those of `entries` that `absent` names, one after the
    /// other, from the hosted provider. The first that is there no longer is
    /// `objects_missing`. What went over the line counts as served, for
    /// `account`, however it ended. Of one that failed that leaves out the last
    /// piece, of which nobody knows how much went.
    pub(super) async fn send(
        &self,
        node: &Node,
        account: AccountId,
        entries: &[ObjectEntry],
        absent: &[ContentId],
    ) -> Result<(), Failure> {
        let (mut bytes, mut outcome) = (0, Ok(()));
        for entry in entries.iter().filter(|entry| absent.contains(&entry.id())) {
            outcome = self.send_one(node, account, entry, &mut bytes).await;
            if outcome.is_err() {
                break;
            }
        }
        if bytes > 0 {
            let sent = BTreeMap::from([(account, bytes)]);
            super::relay::meter(self, "media_node_uploads", sent).await?;
        }
        outcome
    }

    /// Sends `node` one object under a grant of the hub's own, which needs no
    /// row in `media.grants` for the reason that [`Self::grant_derived`] gives.
    async fn send_one(
        &self,
        node: &Node,
        account: AccountId,
        entry: &ObjectEntry,
        bytes: &mut u64,
    ) -> Result<(), Failure> {
        let (id, size, storage) = (entry.id(), entry.size(), &self.hosted.storage);
        if storage.object_size(id).await.map_err(super::storage)? != Some(size) {
            return Err(missing(vec![id]));
        }
        derivation::refuse_delisted(self.pool, &[id]).await?;
        let mut tx = begin(self.pool).await?;
        lock_standing(&mut tx, self.accounts, &account).await?;
        let issued_at = self.directory.hub_clock(&mut tx).await?;
        record_at_provider(&mut tx, &node.provider, &[id]).await?;
        tx.commit().await?;
        let key = self.hosted.grant_key.key_id();
        let what = (id, size, entry.media_type());
        let grant = sign_grant(self.hosted, node.provider, account, key, what, issued_at)?;
        // A piece is read once the upload wants it, so a caller that waits for
        // a slot holds none, and the one before is on its way then.
        let (to, from) = mpsc::channel(1);
        let pieces = Pieces::new(size, from);
        let wanted = pieces.wanted();
        let read = async move {
            let (mut start, mut sent) = (0, 0);
            while start < size {
                tokio::select! {
                    biased;
                    () = to.closed() => break,
                    want = wanted.acquire() => match want {
                        Ok(want) => want.forget(),
                        Err(_) => break,
                    },
                }
                sent = start;
                let end = size.min(start.saturating_add(PIECE));
                let piece = storage.read_range(id, ByteRange { start, end }).await;
                let Some(piece) = piece.map_err(super::storage)? else {
                    break;
                };
                if to.send(Bytes::from(piece)).await.is_err() {
                    break;
                }
                start = end;
            }
            Ok::<_, Failure>((start, sent))
        };
        let upload = node.upload(&grant.envelope, pieces);
        let (read, stored) = tokio::join!(read, upload);
        let (all, sent) = read?;
        *bytes = bytes.saturating_add(if stored.is_ok() { all } else { sent });
        stored
    }
}

/// Whether a manifest of `account` that it did not delete names the original
/// `entry`, which the hub then had in its hands before.
pub(super) async fn is_published(
    pool: &PgPool,
    account: &AccountId,
    entry: &ObjectEntry,
) -> Result<bool, Failure> {
    let published = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1 FROM media.manifest_objects o JOIN media.manifests m USING (manifest_id)
             WHERE o.content_id = $1 AND o.size = $2 AND o.role = 1 AND m.account = $3
               AND m.envelope IS NOT NULL)",
    )
    .bind(&entry.id().to_bytes()[..])
    .bind(text::u64_to_db(entry.size())?)
    .bind(&account.as_bytes()[..])
    .fetch_one(pool)
    .await?;
    Ok(published)
}

/// A lease the node acknowledged, with every object present.
struct Leased {
    envelope: SignedLease,
    issued_at: UnixTime,
    retain_until: UnixTime,
}

/// Leases every object of `manifest` at `node` for `term` seconds, or until
/// its story ends, whichever is sooner.
async fn lease(
    hub: &Hub<'_>,
    node: &Node,
    manifest: &Manifest,
    manifest_id: &ContentId,
    term: u64,
) -> Result<Leased, Failure> {
    let issued_at = {
        let mut conn = hub.pool.acquire().await?;
        hub.directory.peek_hub_clock(&mut conn).await?
    };
    if let Err(error) = manifest.check_publishable(issued_at) {
        persist_clock(hub.pool, hub.directory, issued_at).await?;
        return Err(Failure::protocol(error));
    }
    let retain_until = issued_at.saturating_add(term);
    let retain_until = manifest
        .expires_at()
        .map_or(retain_until, |end| end.min(retain_until));
    let objects: Vec<ContentId> = manifest.objects().iter().map(ObjectEntry::id).collect();
    let terms = (node.provider, issued_at, retain_until);
    let envelope = sign_lease(
        hub.hosted,
        &manifest.account(),
        manifest_id,
        terms,
        &objects,
    )?;
    let absent = node
        .deliver(&hub.hosted.grant_key, &envelope, issued_at)
        .await?;
    if !absent.is_empty() {
        return Err(missing(absent));
    }
    Ok(Leased {
        envelope,
        issued_at,
        retain_until,
    })
}

/// Registers `manifest`, which [`check::verify`] accepted, at `node`.
pub(crate) async fn register_at_node(
    acting: &Acting<'_>,
    node: Node,
    signed: &SignedManifest,
    manifest: Manifest,
    env: &Env,
) -> Result<Outcome, Failure> {
    let (state, account) = (acting.state, acting.account);
    let (hub, manifest_id) = (crate::derivation::hub(state)?, signed.content_id());
    node.address()?;
    check::locations(&manifest, &node.provider, false)?;
    let types = manifest.objects().iter().map(ObjectEntry::media_type);
    refuse_videos(state, types)?;
    node.gathered(state, &manifest, manifest_id).await?;
    let term = hub.hosted.limits.lease_term_secs;
    let leased = lease(&hub, &node, &manifest, &manifest_id, term).await?;

    let mut tx = begin(hub.pool).await?;
    lock_manifest(&mut tx, &manifest_id).await?;
    acting.lock(&mut tx).await?;
    if let Some(earlier) = row(&mut tx, &manifest_id).await? {
        return retry(tx, hub.directory, &account, signed, earlier).await;
    }
    let key = signed.signer_key_id();
    let standing = hub.directory.lock_device_key(&mut tx, &key).await?;
    let received_at = hub
        .directory
        .hub_clock_at_least(&mut tx, leased.issued_at)
        .await?;
    let photos = manifest.objects().iter().filter(|entry| !is_video(entry));
    let photos: Vec<ContentId> = photos.map(ObjectEntry::id).collect();
    let refused = match nodes::target(&mut tx, &account).await? {
        Some((provider, _, true)) if provider == node.provider => Some(silent()),
        Some((provider, _, false)) if provider == node.provider => {
            // Without its preview the job must fetch the object again.
            let kept = previews::wait_for(&mut tx, &photos, received_at).await?;
            (!kept).then(|| crate::nodes::pending(Vec::new()))
        }
        // The account's node changed meanwhile.
        _ => {
            let objects = manifest.objects().iter().map(ObjectEntry::id);
            Some(check::elsewhere(objects.collect()))
        }
    };
    if let Some(failure) = refused {
        tx.commit().await?;
        return Err(failure);
    }
    let lease = LeaseRecord {
        envelope: &leased.envelope,
        provider: node.provider,
        issued_at: leased.issued_at,
        retain_until: leased.retain_until,
        next_attempt_at: next_attempt(leased.retain_until, term),
    };
    accept(tx, signed, &account, standing, received_at, &lease, env).await
}

/// Refuses a video for a node at a hub that makes no smaller versions: a line
/// at home sends the original to few people at once. Sound has none.
pub(super) fn refuse_videos(
    state: &AppState,
    mut types: impl Iterator<Item = MediaType>,
) -> Result<(), Failure> {
    if state.extension::<Transcoders>().is_some() || types.all(|kind| kind != MediaType::Mp4) {
        return Ok(());
    }
    Err(Failure::refuse(
        Code::NodePhotosOnly,
        "This account uploads to its own node, and this hub makes no smaller versions of videos.",
    ))
}

/// Gate steps 1 to 3 for one object at `node`. A verdict kept from an earlier
/// scan counts only while the hub also holds the preview; otherwise it fetches
/// the object again. It takes a scan slot only with the whole object in hand.
pub(super) async fn scan_at_node(
    hub: &Hub<'_>,
    node: &Node,
    account: AccountId,
    entry: &ObjectEntry,
    image: ImageType,
) -> Result<Scanned, Failure> {
    let Hub { pool, hosted, .. } = *hub;
    let Some((key, size)) = verdict_key(hosted, entry)? else {
        return Ok(Scanned::Verdict(Verdict::Refused(Code::ImageOverLimit)));
    };
    if previews::is_kept(pool, &entry.id()).await?
        && let Some(verdict) = kept_verdict(pool, &key).await?
    {
        return Ok(Scanned::Verdict(verdict));
    }
    let _in_hand = node.room_for(size.get()).await?;
    let bytes = match node.fetch(entry.id(), size.get()).await? {
        Fetched::Verified(bytes) => bytes,
        Fetched::Absent => return Ok(Scanned::Absent),
        Fetched::SizeMismatch => return Ok(Scanned::SizeMismatch),
        Fetched::HashMismatch => return Ok(Scanned::HashMismatch),
    };
    let _turn = hosted.scans.account_turn(account).await;
    let _slot = hosted.scans.slot().await?;
    let (verdict, shown) = scan_bytes(pool, hosted, &entry.id(), bytes, image).await?;
    let hints = shown.as_ref().map(|shown| &shown.hints);
    keep_verdict(pool, &key, verdict, hints).await?;
    if let Some(shown) = shown {
        previews::store(hub, &entry.id(), shown.preview).await?;
    }
    Ok(Scanned::Verdict(verdict))
}
