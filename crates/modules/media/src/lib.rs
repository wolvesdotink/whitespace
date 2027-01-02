//! The media module: upload grants, media manifests and the leases that
//! keep their objects at the hub's hosted storage provider.
//!
//! A device asks the hub for an upload grant (section 10.2 of
//! `docs/protocol/storage.md`), uploads the bytes to the hosted provider
//! with it, signs a media manifest (section 8) that lists the objects, and
//! registers the manifest with the hub. The hub runs the publish gate of
//! section 8. For a new registration, the hub fetches, verifies and scans
//! the objects it holds no verdict for, see [`Scanner`]. It then sends the provider the lease that keeps them on the condition that
//! every object is present, and accepts the manifest only once the
//! provider's acknowledgement reports every object present. It records the
//! receipt time from the hub clock and keeps the exact envelope.
//!
//! The module reads key standings and the hub clock through
//! [`ws_core::KeyDirectory`], which the identity module implements, and
//! reaches the provider through [`HostedStorage`]. It implements
//! [`ws_core::ManifestRecords`] as [`MediaRecords`], for the posts module
//! later. The app puts the directory, the records and [`HostedMedia`] into
//! the [`ws_core::AppState`].
//!
//! # Routes
//!
//! | Route | Signed | What it does |
//! |---|---|---|
//! | `POST /media/grants` | yes | Signs an upload grant for the caller |
//! | `PUT /media/manifests/{manifest_id}` | yes | Registers a manifest of the caller |
//! | `GET /media/manifests/{manifest_id}` | yes | Reads a manifest of the caller, its receipt and its objects |
//! | `DELETE /media/manifests/{manifest_id}` | yes | Deletes a manifest of the caller |
//! | `POST /media/nodes` | yes | Connects the caller's storage node |
//! | `GET /media/nodes` | yes | Reads the caller's storage node |
//! | `DELETE /media/nodes` | yes | Disconnects the caller's storage node |
//! | `GET /media/relay/{post_or_story_id}/v1/objects/{object_id}` | no | Brings a photo from the node that holds it |
//! | `GET /media/relay-for-members/{post_or_story_id}/v1/objects/{object_id}` | yes | The same, also for a post or a story in a project the caller reads as a member |
//! | `PUT /media/scans/{media_type}/{content_id}` | yes | Reports an uploaded video or file of sound to be scanned |
//! | `GET /media/scans/{media_type}/{content_id}` | yes | Reads where that scan stands |
//! | `PUT /media/pictures/{page}` | yes | Sets the picture of a page the caller edits |
//! | `DELETE /media/pictures/{page}` | yes | Removes it |
//! | `GET /media/pictures/{page}/{content_id}` | no | The picture a page shows |
//! | `GET /media/member-pictures/{page}/{content_id}` | yes | The same, also for a page its members alone read |
//! | `GET /storage/v1/providers/{provider_id}/delistings` | no | A signed page of a storage provider's delist list |
//!
//! The hub authorizes `GET /media/manifests/{manifest_id}` only for the
//! creating account. An observer who can read the application messages
//! can learn content ids from grant requests and uploads and the signed
//! manifest envelope from registration. A provider serves any available
//! object to a requester who knows its content id. The gate controls what
//! the hub serves. Confidentiality of unpublished media is outside this
//! version's application-layer guarantees.
//!
//! # Hosted storage off
//!
//! Without a [`HostedMedia`] in the app state, which holds the hub grant
//! key too, every route but `GET` and `DELETE /media/nodes` answers
//! `hosted_storage_off` (503) for otherwise valid requests, and the renewal
//! renews nothing. The background task periodically removes grants that
//! have expired by the hub clock plus the allowed skew, including while
//! hosted storage is disabled.
//!
//! # Times, locks and leases
//!
//! The store's module docs give the steps of a registration, the order of
//! every lock and why it has no cycle, why a revocation never falls before
//! the receipt time of a manifest the hub accepted, what a retry gets, and
//! how leases keep and then release objects. In short: a story's lease
//! ends at its expiry time and is never extended past it; a manifest without an
//! expiry time gets a lease of the configured term that [`renew_leases`]
//! renews while the manifest is live. Renewal transactions for a manifest
//! run one at a time. If a transaction ends before recording its outcome,
//! a later failure update applies only if the attempt counter still
//! matches. Deleting a manifest stops future renewals, and the hosted
//! provider then ends the account's hold on its objects, unless another
//! manifest of the account keeps them. A provider the hub does not run
//! keeps them until every lease and upload hold ends, including clock
//! skew. The
//! hub records the greatest lease deadline whose acknowledgement it
//! successfully stored. The provider continues to honor every applied
//! lease and upload hold through its deadline plus clock skew, including a
//! lease whose acknowledgement the hub failed to record.
//!
//! # Derived objects
//!
//! [`store_derived`] uploads an object the hub made from an original of a
//! manifest, and [`attach_derivation`] records that the hub made it, in a
//! derivation the hub media key signed, and leases it with the manifest.
//! [`scan_next_video`] derives the segments and playlists of a video, and the
//! registration attaches them. [`convert_next_video`] has a service make
//! smaller versions of it, after the post is out, and
//! [`make_next_photo_versions`] makes those of a photo.
//!
//! # Storage nodes
//!
//! A person connects a node of their own with the code it printed, see
//! [`Nodes`]. [`check_nodes`] asks every connected node once a day whether
//! it still answers, and [`renew_node_leases`] renews what is there. People
//! connect nodes and upload there only with [`Nodes::with_uploads`]. With a [`Relay`]
//! viewers get the photos there through the hub, and [`write_relayed`] reports
//! what that sent.
//!
//! # Known pictures
//!
//! A hub with a [`ws_core::ModerationScanner`]
//! ([`HostedMedia::with_known_images`]) asks a list of known pictures of child
//! abuse about each picture it scans, with fingerprints alone, and
//! [`ask_about_waiting_pictures`] asks again when the list gave no answer. A
//! picture on the list is served to nobody, nor is what it is the poster of
//! ([`withheld`]).
//!
//! # Account deletion
//!
//! The module handles `identity.account_deleted`: the handler removes the
//! account's manifests, their objects and leases, its grants and its
//! connection to a node, and
//! ends the account at the hosted provider with
//! [`ws_storage::end_account`]. That revokes its grants, ends its holds,
//! stops serving at once every object no other account holds, and leaves
//! the bytes to the provider's sweep. A grant, a registration and a
//! manifest deletion hold the account's standing until they commit and
//! refuse a deleted account with `account_deleted`. The module docs of
//! `store` say how, and why nothing outlasts the erasure. A provider the
//! hub does not run keeps the objects until their leases end.
//!
//! # Account export
//!
//! The module adds the section `media` to the account export: the storage
//! node of the account, every manifest of the account with its envelope as
//! received, and the ids and times of the manifests it deleted. The crate
//! README has the format.
//!
//! # Not done yet
//!
//! - Manifests with an AVIF or HEIC image, which the hub refuses with
//!   `media_type_not_supported`.
//! - A scan of what a video shows (moderation). The scans check the structure,
//!   the limits and the metadata.
//! - Previews in the feed (posts section 10.4).
//! - Videos and sound on storage nodes.
//! - Usage metering.
//! - Telling a provider the hub does not run that an account was deleted.
//! - Application-layer confidentiality for unpublished media. An observer
//!   who can read the application messages can learn content ids from
//!   grant requests and uploads and the signed manifest envelope from
//!   registration. A provider serves any available object to a requester
//!   who knows its content id. The gate controls what the hub serves.
//!   Confidentiality of unpublished media is outside this version's
//!   application-layer guarantees. This needs an owner decision.
//!
//! # Answers
//!
//! Every refusal is an RFC 9457 problem with a `code` member, see
//! [`Code`], and an `objects` member with the content ids at fault when
//! some objects are. Every answer but the picture of a page carries
//! `Cache-Control: no-store`.
//!
//! # Events
//!
//! A registration publishes `media.manifest_registered` and a deletion
//! `media.manifest_deleted` through the outbox, in the same transaction,
//! see [`events`].
//!
//! # Tests
//!
//! The tests of races live in the crate's own unit test target, in
//! `src/tests`, with the hooks of the module `hooks`, which exist only
//! under `cfg(test)`. The tests of the routes live in `tests/`. Both share
//! the helpers in `tests/common`, which stand in for the request verifier,
//! the key directory and the hosted provider. The tests in `bins/ws-api`
//! run the routes with the real identity module and a real provider.

mod acting;
mod avif;
mod check;
mod derivation;
mod env;
mod erasure;
mod error;
pub mod events;
mod export;
mod hooks;
mod hosted;
mod keys;
mod known;
mod nodes;
mod peaks;
mod photos;
mod previews;
mod records;
mod relay;
mod renditions;
mod routes;
mod scan;
mod store;
#[cfg(test)]
mod tests;
mod text;
mod video;

// Lets the helpers in `tests/common`, which `src/tests` shares with the
// integration tests, name this crate as `ws_media` in both places.
#[cfg(test)]
extern crate self as ws_media;

use std::sync::Arc;
use utoipa_axum::router::OpenApiRouter;

use ws_core::{AccountExport, AppState, Migration, Module, Subscription};

use crate::env::Env;

pub use avif::{AvifDecoder, AvifEncoder};
pub use derivation::{DerivationError, attach_derivation, store_derived};
pub use error::{Code, RETRY_AFTER_SECS};
pub use hosted::{
    Apply, DEFAULT_LEASE_TERM_SECS, DEFAULT_MAX_STORED_BYTES, DEFAULT_MAX_UPLOADS, Fetched,
    HostedMedia, HostedStorage, LeaseAnswer, Limits, MAX_LEASE_TERM_SECS, MAX_MAX_UPLOADS,
    MIN_LEASE_TERM_SECS, ProviderStorage, ScanSize, SettingsError, StorageFailure, StorageFuture,
};
pub use keys::{GrantKey, parse_grant_verifying_key};
pub use known::withheld;
pub use nodes::{
    NODE_FETCHES, NodeAccess, NodeFuture, Nodes, check_nodes, renew_node_leases,
    renew_reversed_at_nodes,
};
pub use photos::{PHOTO_POLL_SECS, make_next_photo_versions};
pub use records::{Delister, MediaRecords};
pub use relay::{RELAY_FETCHES, Relay, write_relayed};
pub use renditions::{
    CONVERSION_POLL_SECS, CONVERSIONS_PER_SERVER, InvalidAddress, Transcoders, convert_next_video,
};
pub use routes::{
    AttachmentBody, BACKUP_BODY_LIMIT, BODY_LIMIT_BYTES, BackupBody, BackupIndexView, BackupList,
    BackupReceipt, BackupView, ConnectBody, GrantBody, GrantView, ManifestView, NO_STORE,
    NewManifest, NodeView, ObjectView, OwnNodeView, PictureView, ReceiptView, ScanView,
};
pub use scan::{ImageScanner, SCAN_SLOTS, SCANNER_REVISION, Scanner, Shown, scans};
pub use store::attachments::attached_objects;
pub use store::preserved::{Preserved, preserved};
pub use store::unposted::UNPOSTED_SECS;
pub use store::{
    GRANT_UPLOAD_RATE, MAX_OPEN_GRANTS, MIN_GRANT_LIFETIME_SECS, RENEW_BATCH, RENEW_MARGIN_SECS,
    RENEW_RETRY_MAX_SECS, RENEW_RETRY_MIN_SECS, RenewReport, grant_lifetime, renewed_objects,
};
pub use video::{ScanState, VIDEO_SCAN_POLL_SECS, VIDEO_SCAN_SLOTS, scan_next_video};

/// How often the binary should call [`renew_leases`] and [`check_nodes`],
/// each in a task of its own: every ten minutes.
/// The renewal worker starts attempting renewal before the current lease
/// ends, with scheduling margin for polling, backlog and failed attempts:
/// a lease is due [`RENEW_MARGIN_SECS`] before half its term remains, and
/// the shortest term is two days.
pub const RENEW_INTERVAL_SECS: u64 = 600;

/// How long the binary should wait between two calls of [`renew_reversed`],
/// and of [`renew_reversed_at_nodes`].
pub const REVERSAL_POLL_SECS: u64 = 2;

/// The media module.
#[derive(Default)]
pub struct Media {
    env: Env,
}

impl Media {
    /// The module.
    pub fn new() -> Self {
        Self::default()
    }

    /// The same module, pausing at the points `hooks` asks for. Only in
    /// this crate's unit tests.
    #[cfg(test)]
    pub(crate) fn with_hooks(mut self, hooks: std::sync::Arc<dyn hooks::Hooks>) -> Self {
        self.env = self.env.with_hooks(hooks);
        self
    }
}

impl Module for Media {
    fn name(&self) -> &'static str {
        "media"
    }

    fn migrations(&self) -> Vec<Migration> {
        vec![
            Migration::new(
                1,
                "grants, manifests and leases",
                include_str!("../migrations/0001_media.sql"),
            ),
            Migration::new(
                2,
                "the accounts of earlier events",
                include_str!("../migrations/0002_event_accounts.sql"),
            ),
            Migration::new(
                3,
                "scan verdicts",
                include_str!("../migrations/0003_scanned_objects.sql"),
            ),
            Migration::new(
                4,
                "display hints",
                include_str!("../migrations/0004_display_hints.sql"),
            ),
            Migration::new(
                5,
                "the delist list",
                include_str!("../migrations/0005_delisted.sql"),
            ),
            Migration::new(
                6,
                "whether the provider was told of a delisting",
                include_str!("../migrations/0006_provider_told.sql"),
            ),
            Migration::new(
                7,
                "derived objects",
                include_str!("../migrations/0007_derived_objects.sql"),
            ),
            Migration::new(
                8,
                "the delist list of each provider",
                include_str!("../migrations/0008_delist_feeds.sql"),
            ),
            Migration::new(
                9,
                "scans of videos",
                include_str!("../migrations/0009_video_scans.sql"),
            ),
            Migration::new(
                10,
                "facts of videos",
                include_str!("../migrations/0010_video_facts.sql"),
            ),
            Migration::new(
                11,
                "connected storage nodes",
                include_str!("../migrations/0011_nodes.sql"),
            ),
            Migration::new(
                12,
                "manifests kept for a case",
                include_str!("../migrations/0012_kept.sql"),
            ),
            Migration::new(
                13,
                "previews of images on nodes",
                include_str!("../migrations/0013_previews.sql"),
            ),
            Migration::new(
                14,
                "smaller versions of videos",
                include_str!("../migrations/0014_renditions.sql"),
            ),
            Migration::new(
                16,
                "leases a node refused",
                include_str!("../migrations/0016_refused_leases.sql"),
            ),
            Migration::new(
                17,
                "peaks of sounds",
                include_str!("../migrations/0017_peaks.sql"),
            ),
            Migration::new(
                18,
                "media kept of a removal",
                include_str!("../migrations/0018_preserved.sql"),
            ),
            Migration::new(
                19,
                "smaller versions of photos",
                include_str!("../migrations/0019_photo_jobs.sql"),
            ),
            Migration::new(
                20,
                "pictures of pages",
                include_str!("../migrations/0020_pictures.sql"),
            ),
            Migration::new(
                21,
                "what a list of known pictures said",
                include_str!("../migrations/0021_known_images.sql"),
            ),
            Migration::new(
                22,
                "known pictures whose posts are withheld",
                include_str!("../migrations/0022_known_images_held.sql"),
            ),
            Migration::new(
                23,
                "known pictures of pages",
                include_str!("../migrations/0023_known_pictures.sql"),
            ),
            Migration::new(
                24,
                "attachments of private messages",
                include_str!("../migrations/0024_attachments.sql"),
            ),
            Migration::new(
                25,
                "backups of messages",
                include_str!("../migrations/0025_backups.sql"),
            ),
            Migration::new(
                26,
                "versions of videos on nodes for moderators",
                include_str!("../migrations/0026_kept_versions.sql"),
            ),
            Migration::new(
                27,
                "when to ask who needs a manifest",
                include_str!("../migrations/0027_unposted.sql"),
            ),
            Migration::new(
                28,
                "known pictures inside plain edges",
                include_str!("../migrations/0028_known_pictures_in_edges.sql"),
            ),
            Migration::new(
                29,
                "smaller versions of videos that hold a quality",
                include_str!("../migrations/0029_rendition_quality.sql"),
            ),
        ]
    }

    fn routes(&self) -> OpenApiRouter<AppState> {
        routes::router(self.env.clone())
    }

    fn fixed_routes(&self) -> OpenApiRouter<AppState> {
        routes::delist_router()
    }

    fn subscriptions(&self) -> Vec<Subscription> {
        vec![
            erasure::erase_on_deletion(),
            erasure::end_backups_on_recovery(),
            erasure::end_picture_of_project(),
            erasure::delist_on_removal(),
            erasure::delist_on_story_removal(),
            erasure::delist_on_warning(),
            erasure::delete_on_release(),
            erasure::end_on_deletion(),
        ]
    }

    fn account_export(&self) -> Option<Arc<dyn AccountExport>> {
        Some(Arc::new(export::MediaExport))
    }
}

/// How often the binary should call [`ask_about_waiting_pictures`].
pub const ASK_AGAIN_SECS: u64 = 300;

/// Asks the list of known pictures again about each picture for which it gave
/// no answer, until it gives none, which a hub without a list does not. Then
/// withholds what people published before the list knew a picture of it.
///
/// # Errors
///
/// A [`RenewError`] if the database fails.
pub async fn ask_about_waiting_pictures(state: &AppState) -> Result<(), RenewError> {
    let failed = |failure: error::Failure| RenewError(format!("{failure:?}"));
    let list = state.extension::<HostedMedia>();
    if let Some(list) = list.and_then(|hosted| hosted.known.as_ref()) {
        known::ask_waiting(state.pool(), list)
            .await
            .map_err(failed)?;
    }
    known::hold_matched(state).await.map_err(failed)?;
    known::hold_pictures(state).await.map_err(failed)
}

/// Why [`renew_leases`], [`check_nodes`] or [`ask_about_waiting_pictures`]
/// failed.
#[derive(Debug)]
pub struct RenewError(String);

impl std::fmt::Display for RenewError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RenewError {}

/// Renews the leases that are due, see the store's module docs, and
/// removes the rows of expired grants, those of scans of videos that ended a
/// day ago without a verdict, and the peaks of sounds that no live manifest
/// names. The binary calls it every
/// [`RENEW_INTERVAL_SECS`], also while hosted storage is off. Several
/// processes may call it at once. Renewal attempts for a manifest run one at a time, and each attempt records its acknowledgement or failure before another attempt starts.
/// Renews nothing while hosted storage is off, and still removes expired
/// grants then. First it delists what was derived from an original after
/// the decision that delisted the original, and drops the previews and the
/// pictures of pages that nothing needs any more. Last it asks about up to 1,000
/// manifests older than [`UNPOSTED_SECS`] and deletes those that nobody published
/// with. It leaves them while hosted storage is off, as it leaves all media.
///
/// # Errors
///
/// A [`RenewError`] if the app has no key directory or does not say who needs a
/// manifest, or the database fails while it reads the due leases and manifests,
/// removes grants or delists.
pub async fn renew_leases(state: &AppState) -> Result<RenewReport, RenewError> {
    let failed = |failure: error::Failure| RenewError(format!("{failure:?}"));
    let directory = state
        .key_directory()
        .ok_or_else(|| RenewError("the app has no key directory".to_owned()))?;
    let grants_reclaimed = store::reclaim_grants(state.pool(), directory)
        .await
        .map_err(failed)?;
    store::reclaim_scans(state.pool(), directory)
        .await
        .map_err(failed)?;
    let Some(hosted) = state.extension::<HostedMedia>() else {
        return Ok(RenewReport {
            grants_reclaimed,
            ..RenewReport::default()
        });
    };
    store::tell_provider(state.pool()).await.map_err(failed)?;
    let provider = hosted.storage.provider_id();
    store::previews::drop_unneeded(state.pool(), directory, &provider)
        .await
        .map_err(failed)?;
    if let Some(cases) = state.content_cases() {
        store::pictures::drop_unneeded(state.pool(), cases)
            .await
            .map_err(failed)?;
    }
    let mut report = store::renew_due(
        state.pool(),
        directory,
        hosted,
        None,
        store::Due::ByClock,
        RENEW_BATCH,
        &Env::default(),
    )
    .await
    .map_err(failed)?;
    store::attachments::renew(state, hosted, RENEW_BATCH, &mut report)
        .await
        .map_err(failed)?;
    let most = store::unposted::UNPOSTED_BATCH;
    let unposted = store::unposted::delete_unposted(state, most, &Env::default())
        .await
        .map_err(failed)?;
    Ok(RenewReport {
        unposted,
        grants_reclaimed,
        ..report
    })
}

/// Renews the leases at the hosted provider that the reversal of a removal
/// gives back, so that it serves the photos, videos and sounds again, and no
/// other lease. One that fails waits for [`renew_leases`]. The binary calls it
/// every [`REVERSAL_POLL_SECS`]: the handler that learns of the reversal runs
/// in `ws-worker`, which can sign no lease. Several processes may call it at
/// once. Renews nothing while hosted storage is off.
///
/// # Errors
///
/// A [`RenewError`] if the app has no key directory or the database fails
/// while it reads the leases.
pub async fn renew_reversed(state: &AppState) -> Result<RenewReport, RenewError> {
    let failed = |failure: error::Failure| RenewError(format!("{failure:?}"));
    let Some(hosted) = state.extension::<HostedMedia>() else {
        return Ok(RenewReport::default());
    };
    let directory = routes::directory(state).map_err(failed)?;
    let env = Env::default();
    let due = store::Due::by_reversal(state).map_err(failed)?;
    store::renew_due(
        state.pool(),
        directory,
        hosted,
        None,
        due,
        RENEW_BATCH,
        &env,
    )
    .await
    .map_err(failed)
}
