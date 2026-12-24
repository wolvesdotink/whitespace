//! A registration whose objects are at the node the account uploads to. See
//! "Publishing with a node" in `docs/decisions/0005-connect-a-node.md`.
//!
//! In order:
//!
//! 1. In a job that outlives the request ([`gather`]): fetches, verifies and
//!    scans every object, keeps its preview, and delivers a lease of
//!    [`FIRST_LEASE_SECS`]. Over HTTP a lease applies to absent objects too, so
//!    this one shows cheaply whether the node holds them all.
//! 2. In the request: delivers the lease for the intended retention.
//! 3. In one transaction, with the locks of a registration at the hosted
//!    provider: checks that the node is still the account's and not suspended,
//!    verifies the manifest again, makes the previews wait for it, and records
//!    it.
//!
//! No lock and no connection is held while the node answers. A refusal after
//! step 2 leaves the holds of that lease at the person's own node.

use super::previews;
use super::*;
use crate::nodes::silent;

/// How long the first lease keeps the objects.
const FIRST_LEASE_SECS: u64 = 3600;

/// Step 1.
pub(crate) async fn gather(
    hub: &Hub<'_>,
    node: &Node,
    manifest: &Manifest,
    manifest_id: &ContentId,
) -> Result<(), Failure> {
    let objects: Vec<ContentId> = manifest.objects().iter().map(ObjectEntry::id).collect();
    derivation::refuse_delisted(hub.pool, &objects).await?;
    scan_objects(hub, Some(node), manifest.account(), manifest).await?;
    lease(hub, node, manifest, manifest_id, FIRST_LEASE_SECS).await?;
    Ok(())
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
    let mut videos = manifest.objects().iter().map(ObjectEntry::media_type);
    if videos.any(|media_type| VIDEO_TYPES.contains(&media_type)) {
        return Err(photos_only());
    }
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
    let objects: Vec<ContentId> = manifest.objects().iter().map(ObjectEntry::id).collect();
    let refused = match nodes::target(&mut tx, &account).await? {
        Some((provider, _, true)) if provider == node.provider => Some(silent()),
        Some((provider, _, false)) if provider == node.provider => {
            // Without its preview the job must fetch the object again.
            let kept = previews::wait_for(&mut tx, &objects, received_at).await?;
            (!kept).then(|| crate::nodes::pending(Vec::new()))
        }
        // The account's node changed meanwhile.
        _ => Some(check::elsewhere(objects)),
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

/// The refusal of a video or a file of sound for a node, which holds photos
/// alone for now.
pub(super) fn photos_only() -> Failure {
    Failure::refuse(
        Code::NodePhotosOnly,
        "This account uploads to its own node, which takes photos only.",
    )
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
