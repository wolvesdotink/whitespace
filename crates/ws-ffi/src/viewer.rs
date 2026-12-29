//! What a viewer keeps to verify what the hub serves.

mod drafts;
mod figures;
mod stored;
mod terms;

use core::fmt;
use std::sync::{Mutex, PoisonError};

use ws_crypto::{ContentHash, VerifyingKey};
use ws_protocol::directory::SignedProviderEntry;
use ws_protocol::directory::{
    DirectoryState, HubKeyRole, HubKeyring, RootKeyChain, RootKeyPins, RootKeyStep,
    SignedRootKeyStatement,
};
use ws_protocol::identity::{Audience, DeviceState, ROOT_KEY_ALGORITHM};
use ws_protocol::post::{Block, KeyStatus};
use ws_protocol::story::{PublishedStory, Story, StoryContent};
use ws_protocol::{
    AccountId, ContentId, KeyId, Manifest, MediaType, ObjectEntry, ObjectRole, ProviderId,
    SignedDerivation, TimeFloor, UnixTime, VerifiedDerivation, VerifiedManifest,
};

pub use self::figures::VerifiedFigures;
use self::stored::{MAGIC, Stored, VERSION, put_len, write_list};
use crate::encoding::{self, base64url, hex};
use crate::error::{ErrorCode, Result};
use crate::{
    BlockKind, DerivedObject, ImageVersion, PostBlock, StoryImage, StoryWords, VerifiedComment,
    VerifiedPost, VerifiedStory, VerifiedStoryContent,
};

/// The key directory state of one viewer of one hub: the hub key
/// certificates it learned, the root keys it pinned, the device
/// revocations it authenticated, and its directory time floor
/// (directory section 10.4).
///
/// It wraps `ws_protocol::directory::DirectoryState` and adds what that
/// type leaves to its caller:
///
/// - It keeps the bytes the protocol says to store: every hub key
///   certificate it added, every pin with its root key changes, the floor
///   and the revocation evidence. [`export_for_device_storage`](Self::export_for_device_storage)
///   writes them as one byte string and [`restore`](Self::restore) reads
///   them back in the order directory section 10.4 asks for: keyring,
///   pins, floor, evidence.
/// - It owns the time floor. Methods that take a time require the
///   device's system clock in whole Unix seconds. The viewer uses the
///   greater of that reading and the stored floor. So the floor never goes
///   back, and the protocol's `clock_went_back` error never reaches the
///   caller. A system clock that is behind cannot make an expired answer fresh
///   again. A clock set ahead can make existing answers expire early and
///   future-dated answers pass their time checks earlier.
///
/// The stored bytes are not signed. Directory section 10.4 allows
/// restoring them only from local state the device trusts to be intact:
/// whoever can change them can relax or tighten the revocation bounds and
/// remove pins. The checksum at their end detects corruption, not a
/// deliberate change. Never restore them from the network or from a
/// backup another party could have changed.
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct ViewerState {
    hub: KeyId,
    inner: Mutex<Inner>,
}

struct Inner {
    state: DirectoryState,
    floor: TimeFloor,
    certificates: Vec<Vec<u8>>,
}

impl Inner {
    /// One reading of the floor for one call.
    fn now(&mut self, system_time: u64) -> UnixTime {
        self.floor.now(UnixTime::from_secs(system_time))
    }

    /// The derivation `envelope` of `manifest`. The key that signed it must be
    /// usable at `now`; the times of the derivation and the manifest are
    /// checked at `at`.
    fn derivation(
        &self,
        envelope: &[u8],
        manifest: &VerifiedManifest,
        now: UnixTime,
        at: UnixTime,
    ) -> Result<VerifiedDerivation> {
        let signed = SignedDerivation::from_bytes(envelope)?;
        let keyring = self.state.keyring();
        let signer = keyring.usable(HubKeyRole::Media, &signed.signer_key_id(), now)?;
        Ok(signed.verify(signer.key(), manifest, at)?)
    }

    /// What a player may load for `original` by the derivation `envelope` of
    /// `manifest`, checked as [`derivation`](Self::derivation) says: its
    /// playlists and its segments of the media type `segments`.
    fn playable(
        &self,
        envelope: &[u8],
        manifest: &VerifiedManifest,
        (original, segments): (ContentId, MediaType),
        now: UnixTime,
        at: UnixTime,
    ) -> Result<Vec<DerivedObject>> {
        let verified = self.derivation(envelope, manifest, now, at)?;
        if verified.contents().source() != original {
            return Err(ErrorCode::UnknownSource.into());
        }
        let playlist = (ObjectRole::HlsPlaylist, MediaType::HlsPlaylist);
        let segment = (ObjectRole::HlsSegment, segments);
        let objects = verified.contents().objects().iter();
        Ok(objects
            .filter_map(|entry| {
                let kind = (entry.role(), entry.media_type());
                (kind == playlist || kind == segment).then(|| DerivedObject {
                    content_id: entry.id().to_text(),
                    size: entry.size(),
                    playlist: kind == playlist,
                    locations: image_fields(entry).locations,
                })
            })
            .collect())
    }
}

/// The media type of the segments that play `original`, or `None` if no video or
/// audio block of `blocks` names it.
fn segments_of(blocks: &[Block], original: ContentId) -> Option<MediaType> {
    blocks.iter().find_map(|block| match block {
        Block::Video(video) if video.original() == original => Some(MediaType::Mp4),
        Block::Audio(audio) if audio.original() == original => Some(MediaType::AudioMp4),
        Block::Video(_)
        | Block::Audio(_)
        | Block::Text(_)
        | Block::Image(_)
        | Block::Unsupported(_) => None,
    })
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ViewerState {
    /// A new state for the hub whose root key is `hub_root_key`: no hub
    /// working keys, no pins, no evidence, and a floor of 0.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for a key that does not
    /// decode, and [`UnsupportedAlgorithm`](ErrorCode::UnsupportedAlgorithm)
    /// for one that is not ML-DSA-87.
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn new(hub_root_key: &[u8]) -> Result<Self> {
        let root = encoding::hub_root_key(hub_root_key)?;
        Ok(Self::from_parts(
            &root,
            Inner {
                state: DirectoryState::new(HubKeyring::new(&root)?, RootKeyPins::new()),
                floor: TimeFloor::new(UnixTime::from_secs(0)),
                certificates: Vec::new(),
            },
        ))
    }

    /// Verifies the directory's answers for `account`, one for each of its
    /// device keys, for the messenger: a JSON list with an entry
    /// `[key, revoked at]` for each, the key in base64url, and `null` for one
    /// that is active.
    ///
    /// # Errors
    ///
    /// The code of the first answer that fails, [`WrongAccount`](ErrorCode::WrongAccount)
    /// for one about another account, and [`Expired`](ErrorCode::Expired) for
    /// one that calls a key active that this state knows as revoked.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "bindings pass lists by value"
    )]
    pub fn key_standings(
        &self,
        account: &[u8],
        standings: Vec<Vec<u8>>,
        system_time: u64,
    ) -> Result<String> {
        let account = encoding::account(account)?;
        let mut inner = self.lock();
        let now = inner.now(system_time);
        let mut list = Vec::with_capacity(standings.len());
        for envelope in &standings {
            let answer = inner.state.verify_standing(envelope, now)?;
            if answer.account() != account {
                return Err(ErrorCode::WrongAccount.into());
            }
            let revoked_at = match answer.status() {
                KeyStatus::RevokedAt(time) => time.as_secs().to_string(),
                KeyStatus::Active => "null".into(),
            };
            if answer.status() == KeyStatus::Active
                && inner
                    .state
                    .knows_revocation(&account, &answer.device_key_id())
            {
                return Err(ErrorCode::Expired.into());
            }
            let key = base64url(answer.device_key().as_bytes());
            list.push(format!("[\"{key}\",{revoked_at}]"));
        }
        Ok(format!("[{}]", list.join(",")))
    }
}

// Not for bindings: UniFFI exports every method of a block it is on.
impl ViewerState {
    fn from_parts(root: &VerifyingKey, inner: Inner) -> Self {
        Self {
            hub: KeyId::of(root),
            inner: Mutex::new(inner),
        }
    }

    /// The device key that `standing` shows acting for `account`, and the
    /// time it was checked at. [`ErrorCode::WrongSigner`] for one that is
    /// revoked, by this answer or an earlier one.
    pub(crate) fn active_device_key(
        &self,
        account: &AccountId,
        standing: &[u8],
        system_time: u64,
    ) -> Result<(VerifyingKey, UnixTime)> {
        let mut inner = self.lock();
        let now = inner.now(system_time);
        let answer = inner.state.verify_standing(standing, now)?;
        if answer.account() != *account {
            return Err(ErrorCode::WrongAccount.into());
        }
        if answer.status() != KeyStatus::Active
            || inner
                .state
                .knows_revocation(account, &answer.device_key_id())
        {
            return Err(ErrorCode::WrongSigner.into());
        }
        Ok((answer.device_key().clone(), now))
    }

    /// The pinned root key of `account`, and the time by the floor.
    pub(crate) fn pinned(
        &self,
        account: &AccountId,
        system_time: u64,
    ) -> (Option<VerifyingKey>, UnixTime) {
        let mut inner = self.lock();
        let now = inner.now(system_time);
        (inner.state.pins().root_key(account).cloned(), now)
    }

    /// The hub of this state, as the audience of what is signed for it.
    pub(crate) fn audience(&self) -> Audience {
        Audience::from_bytes(*self.hub.as_bytes())
    }

    /// Runs `f` on the directory state, at one reading of the floor.
    pub(crate) fn with_state<T>(
        &self,
        system_time: u64,
        f: impl FnOnce(&mut DirectoryState, UnixTime) -> Result<T>,
    ) -> Result<T> {
        let mut inner = self.lock();
        let now = inner.now(system_time);
        f(&mut inner.state, now)
    }

    /// The signed at of the last change in the pin of `account` that `is` asks
    /// for.
    pub(crate) fn last_step(
        &self,
        account: &[u8],
        is: fn(&RootKeyStep) -> bool,
    ) -> Result<Option<u64>> {
        let account = encoding::account(account)?;
        let inner = self.lock();
        let changes = inner.state.pins().chain(&account).map(|c| c.changes());
        let last = changes.unwrap_or_default().iter().rfind(|step| is(step));
        Ok(last.map(|step| step.fields().signed_at.as_secs()))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        // Every method leaves the state consistent before it can fail, so
        // a poisoned lock still holds a consistent value.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ViewerState {
    /// Loads a state from the bytes that
    /// [`export_for_device_storage`](Self::export_for_device_storage)
    /// returned, in this version of the crate or an earlier one, for the hub
    /// whose root key is `hub_root_key`.
    ///
    /// Each hub key certificate is verified again with the hub root key,
    /// the root key changes of each pin again up to its root key, and the
    /// embedded certificate and revocation of each piece of evidence again
    /// against the pins (directory section 10.4). The root keys of the pins,
    /// the floor, and the roles and bounds of the evidence are taken as
    /// stored.
    ///
    /// # Errors
    ///
    /// The errors of the hub root key as for [`new`](Self::new),
    /// [`StateCorrupt`](ErrorCode::StateCorrupt) if the bytes are not a
    /// stored state or fail their checksum,
    /// [`WrongHub`](ErrorCode::WrongHub) if they belong to another hub, and
    /// the error of the first certificate, pin or piece of evidence that
    /// does not load. On an error nothing is loaded.
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn restore(hub_root_key: &[u8], stored: &[u8], system_time: u64) -> Result<Self> {
        let root = encoding::hub_root_key(hub_root_key)?;
        let parsed = Stored::parse(stored)?;
        if parsed.hub != *KeyId::of(&root).as_bytes() {
            return Err(ErrorCode::WrongHub.into());
        }
        let mut floor = TimeFloor::new(UnixTime::from_secs(parsed.floor));
        let now = floor.now(UnixTime::from_secs(system_time));
        let mut keyring = HubKeyring::new(&root)?;
        for certificate in &parsed.certificates {
            keyring.add(certificate, now)?;
        }
        let mut pins = RootKeyPins::new();
        let audience = Audience::of(&root);
        for pin in &parsed.pins {
            let account = encoding::account(pin.account)?;
            let key = encoding::verifying_key(pin.root_key, ROOT_KEY_ALGORITHM)?;
            let chain = RootKeyChain::verify(&account, &key, &pin.changes, &audience, now)?;
            pins.insert_chain(account, chain)?;
        }
        let mut state = DirectoryState::new(keyring, pins).with_clock_floor(now);
        for record in &parsed.evidence {
            state.restore_revocation(record, now)?;
        }
        Ok(Self::from_parts(
            &root,
            Inner {
                state,
                floor,
                certificates: parsed.certificates.iter().map(|c| c.to_vec()).collect(),
            },
        ))
    }

    /// The state as one byte string, for the device's protected storage.
    /// Store it again after every call that changed it: each method that
    /// takes a time can raise the floor, and verification can add evidence.
    pub fn export_for_device_storage(&self) -> Vec<u8> {
        let inner = self.lock();
        let evidence: Vec<Vec<u8>> = inner.state.revocation_evidence().collect();
        let mut out = Vec::new();
        out.extend_from_slice(&MAGIC);
        out.push(VERSION);
        out.extend_from_slice(self.hub.as_bytes());
        out.extend_from_slice(&inner.floor.value().as_secs().to_be_bytes());
        write_list(&mut out, inner.certificates.iter().map(Vec::as_slice));
        let pins = inner.state.pins().iter();
        put_len(&mut out, pins.len());
        for (account, chain) in pins {
            let key = chain.root_key().as_bytes();
            out.extend_from_slice(account.as_bytes());
            put_len(&mut out, key.len());
            out.extend_from_slice(key);
            write_list(&mut out, chain.changes().iter().map(|c| c.as_bytes()));
        }
        write_list(&mut out, evidence.iter().map(Vec::as_slice));
        let checksum = ContentHash::of(&out);
        out.extend_from_slice(checksum.as_bytes());
        out
    }

    /// The directory time floor, in seconds since the Unix epoch: the
    /// latest time the state used.
    pub fn clock_floor(&self) -> u64 {
        self.lock().floor.value().as_secs()
    }

    /// Verifies a hub key certificate envelope with the hub root key and
    /// adds the key it certifies to the keyring (directory section 11.1).
    ///
    /// # Errors
    ///
    /// The envelope and verification errors of directory section 11.1, and
    /// [`RoleConflict`](ErrorCode::RoleConflict). On an error nothing
    /// changes but the floor.
    pub fn add_hub_key_certificate(&self, envelope: &[u8], system_time: u64) -> Result<()> {
        let mut inner = self.lock();
        let now = inner.now(system_time);
        inner.state.keyring_mut().add(envelope, now)?;
        if !inner.certificates.iter().any(|c| c == envelope) {
            inner.certificates.push(envelope.to_vec());
        }
        Ok(())
    }

    /// Pins the root key that the hub's root key statement `envelope`
    /// names for `account`, checks it against the pin, or follows `changes`
    /// to it from the pin (directory sections 8.2 and 8.6). `account` is the
    /// account the viewer asked about, and `changes` are the root key change
    /// envelopes the hub served with the statement, oldest first. Returns
    /// when the hub signed the statement.
    ///
    /// Persist the state afterwards as one: the pin, its changes and the
    /// revocation evidence that still holds under it belong together.
    ///
    /// # Errors
    ///
    /// The envelope and verification errors of directory section 11.4,
    /// [`WrongAccount`](ErrorCode::WrongAccount) for a statement about
    /// another account, [`Expired`](ErrorCode::Expired) for one that names
    /// a root key the pin shows as replaced, the errors of a change,
    /// [`OverLimit`](ErrorCode::OverLimit) for too many of them,
    /// [`BrokenChain`](ErrorCode::BrokenChain) if they do not lead to the
    /// statement's root key,
    /// [`RootKeyChanged`](ErrorCode::RootKeyChanged) if another root key is
    /// pinned and they do not lead on from it,
    /// [`RootKeyReplaced`](ErrorCode::RootKeyReplaced) if they do through an
    /// organisation's replacement of a lost key that the pin does not have, and
    /// [`RootKeyRecovered`](ErrorCode::RootKeyRecovered) if they do through a
    /// person's way back by mail, for which [`recovery`](Self::recovery) is.
    /// On an error no pin changes.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "bindings pass lists of byte strings by value"
    )]
    pub fn pin_root_key(
        &self,
        account: &[u8],
        envelope: &[u8],
        changes: Vec<Vec<u8>>,
        system_time: u64,
    ) -> Result<u64> {
        let account = encoding::account(account)?;
        let statement = SignedRootKeyStatement::from_bytes(envelope)?;
        let changes: Vec<&[u8]> = changes.iter().map(Vec::as_slice).collect();
        let mut inner = self.lock();
        let now = inner.now(system_time);
        let verified = inner.state.pin(&account, &statement, &changes, now)?;
        Ok(verified.contents().answered_at().as_secs())
    }

    /// As [`pin_root_key`](Self::pin_root_key), and takes a replacement that
    /// leads to `agreed` (directory section 8.7): the root key whose code the
    /// person compared with the website, kept from when they were asked. Only
    /// where this device never kept a pin of the organisation is it
    /// [`stated_root_key`](Self::stated_root_key) of this `envelope`. Never
    /// call it for a person's account.
    ///
    /// # Errors
    ///
    /// Those of [`pin_root_key`](Self::pin_root_key),
    /// [`RootKeyReplaced`](ErrorCode::RootKeyReplaced) for every statement
    /// that names another root key than `agreed`, and
    /// [`InvalidInput`](ErrorCode::InvalidInput) or
    /// [`UnsupportedAlgorithm`](ErrorCode::UnsupportedAlgorithm) for an
    /// `agreed` that is not an ML-DSA-87 verifying key.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "bindings pass lists of byte strings by value"
    )]
    pub fn pin_replaced_root_key(
        &self,
        account: &[u8],
        envelope: &[u8],
        changes: Vec<Vec<u8>>,
        agreed: &[u8],
        system_time: u64,
    ) -> Result<u64> {
        let account = encoding::account(account)?;
        let statement = SignedRootKeyStatement::from_bytes(envelope)?;
        let changes: Vec<&[u8]> = changes.iter().map(Vec::as_slice).collect();
        let agreed = encoding::verifying_key(agreed, ROOT_KEY_ALGORITHM)?;
        let mut inner = self.lock();
        let now = inner.now(system_time);
        let state = &mut inner.state;
        let verified = state.pin_replaced(&account, &statement, &changes, now, &agreed)?;
        Ok(verified.contents().answered_at().as_secs())
    }

    /// The root key that the hub's statement `envelope` names for `account`,
    /// to show its code. Pins nothing, and says nothing about who holds it.
    ///
    /// # Errors
    ///
    /// The envelope and verification errors of directory section 11.4, and
    /// [`WrongAccount`](ErrorCode::WrongAccount).
    pub fn stated_root_key(
        &self,
        account: &[u8],
        envelope: &[u8],
        system_time: u64,
    ) -> Result<Vec<u8>> {
        let account = encoding::account(account)?;
        let statement = SignedRootKeyStatement::from_bytes(envelope)?;
        let mut inner = self.lock();
        let now = inner.now(system_time);
        let verified = statement.verify(inner.state.keyring(), now)?;
        if verified.contents().account() != account {
            return Err(ErrorCode::WrongAccount.into());
        }
        Ok(verified.contents().root_key().as_bytes().to_vec())
    }

    /// The signed at of the last replacement of a lost root key in the pin
    /// of `account`, or `None` if it has none. Whoever made the replacement
    /// chose this time, so it can lie before the real one.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for an account that is not
    /// 16 bytes.
    pub fn lost_key_replaced_at(&self, account: &[u8]) -> Result<Option<u64>> {
        self.last_step(account, RootKeyStep::is_replacement)
    }

    /// Pins `root_key` for `account` without a statement: for the account's
    /// own root key, which this device holds or was given by the user
    /// (directory section 8.3). Pinning a key that came from the hub this
    /// way would skip the hub's signature; use
    /// [`pin_root_key`](Self::pin_root_key) for those.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) or
    /// [`UnsupportedAlgorithm`](ErrorCode::UnsupportedAlgorithm) for a key
    /// that is not an ML-DSA-87 verifying key, and
    /// [`RootKeyChanged`](ErrorCode::RootKeyChanged) if another root key is
    /// pinned.
    pub fn pin_own_root_key(&self, account: &[u8], root_key: &[u8]) -> Result<()> {
        let account = encoding::account(account)?;
        let key = encoding::verifying_key(root_key, ROOT_KEY_ALGORITHM)?;
        self.lock().state.insert_pin(account, &key)?;
        Ok(())
    }

    /// The pinned root key of `account`, or `None`.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for an account that is not
    /// 16 bytes.
    pub fn pinned_root_key(&self, account: &[u8]) -> Result<Option<Vec<u8>>> {
        let account = encoding::account(account)?;
        Ok(self
            .lock()
            .state
            .pins()
            .root_key(&account)
            .map(|key| key.as_bytes().to_vec()))
    }

    /// The root key changes that lead to the pinned root key of `account`, as
    /// this state verified them, oldest first. Empty without a pin.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for an account that is not
    /// 16 bytes.
    pub fn root_key_changes(&self, account: &[u8]) -> Result<Vec<Vec<u8>>> {
        let account = encoding::account(account)?;
        let inner = self.lock();
        let changes = inner.state.pins().chain(&account).map(|c| c.changes());
        let changes = changes.unwrap_or_default().iter();
        Ok(changes.map(|c| c.as_bytes().to_vec()).collect())
    }

    /// The signed at of the verified change that replaced `root_key` as the
    /// root key of `account`, or `None` if the pin shows no such change.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for an account that is not
    /// 16 bytes.
    pub fn root_key_replaced_at(&self, account: &[u8], root_key: &[u8]) -> Result<Option<u64>> {
        let account = encoding::account(account)?;
        let inner = self.lock();
        let changes = inner.state.pins().chain(&account).map(|c| c.changes());
        let mut changes = changes.unwrap_or_default().iter();
        let replaced = changes.find(|c| c.old_root_key().as_bytes() == root_key);
        Ok(replaced.map(|c| c.fields().signed_at.as_secs()))
    }

    /// The signed at of each verified change of `account` that lists
    /// `device_key_id` as going on, or with `ended` as ended, oldest first.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for ids of the wrong length.
    pub fn root_key_changes_naming(
        &self,
        account: &[u8],
        device_key_id: &[u8],
        ended: bool,
    ) -> Result<Vec<u64>> {
        let account = encoding::account(account)?;
        let state = if ended {
            DeviceState::Ended
        } else {
            DeviceState::GoesOn
        };
        let entry = (encoding::key_id(device_key_id)?, state);
        let inner = self.lock();
        let changes = inner.state.pins().chain(&account).map(|c| c.changes());
        let changes = changes.unwrap_or_default().iter();
        let fields = changes.map(|c| c.fields());
        let naming = fields.filter(|f| f.devices.contains(&entry));
        Ok(naming.map(|f| f.signed_at.as_secs()).collect())
    }

    /// Verifies a key standing answer (directory section 11.3) and keeps
    /// it as revocation evidence if it carries a revocation. Returns when
    /// the hub recorded the key's certificate, or `None` if the answer does
    /// not say that `device_key_id` acts for `account`: the key is revoked,
    /// also by what the state learned before from another answer, or the
    /// answer is about another one.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for ids of the wrong
    /// length, and the envelope and verification errors of directory section
    /// 11.3.
    pub fn verify_standing(
        &self,
        account: &[u8],
        device_key_id: &[u8],
        envelope: &[u8],
        system_time: u64,
    ) -> Result<Option<u64>> {
        let asked = (
            encoding::account(account)?,
            encoding::key_id(device_key_id)?,
        );
        let mut inner = self.lock();
        let now = inner.now(system_time);
        let standing = inner.state.verify_standing(envelope, now)?;
        let acts = standing.status() == KeyStatus::Active
            && !inner.state.knows_revocation(&asked.0, &asked.1)
            && (standing.account(), standing.device_key_id()) == asked;
        Ok(acts.then(|| standing.contents().certified_at().as_secs()))
    }

    /// Whether the state knows that the device key with key id
    /// `device_key_id` was revoked for `account`.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for ids of the wrong
    /// length.
    pub fn knows_revocation(&self, account: &[u8], device_key_id: &[u8]) -> Result<bool> {
        let account = encoding::account(account)?;
        let id = encoding::key_id(device_key_id)?;
        Ok(self.lock().state.knows_revocation(&account, &id))
    }

    /// Verifies a published post from the bytes the hub served, the one
    /// entry point for a viewer (posts section 11, directory section 10.3):
    /// the publication record, the post envelope, the manifest envelope for
    /// a post with media, and the key standing answers for the post's
    /// signers.
    ///
    /// `requested_post` is the post id the viewer asked for, 33 bytes, or
    /// `None` for a post from a list. `requested_account` is the account
    /// whose list the viewer asked for, or `None` for a feed.
    ///
    /// Only what this returns may be shown. Persist the state afterwards
    /// because the call may have advanced the floor or added evidence.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for a requested id of the
    /// wrong length, then the errors of posts section 11 in its order. A
    /// signer without standing that counts fails with
    /// [`WrongSigner`](ErrorCode::WrongSigner).
    #[expect(clippy::too_many_arguments, reason = "the inputs of posts section 11")]
    pub fn verify_post(
        &self,
        record: &[u8],
        post: &[u8],
        manifest: Option<Vec<u8>>,
        standings: Vec<Vec<u8>>,
        requested_post: Option<Vec<u8>>,
        requested_account: Option<Vec<u8>>,
        system_time: u64,
    ) -> Result<VerifiedPost> {
        let requested_post = requested_post
            .map(|id| ContentId::from_bytes(&id).map_err(|_| ErrorCode::InvalidInput))
            .transpose()?;
        let requested_account = requested_account
            .map(|a| encoding::account(&a))
            .transpose()?;
        let mut inner = self.lock();
        let now = inner.now(system_time);
        let published = inner.state.verify_published_post(
            record,
            post,
            manifest.as_deref(),
            standings.iter().map(Vec::as_slice),
            requested_post.as_ref(),
            requested_account.as_ref(),
            now,
        )?;
        let record = published.publication().contents();
        let manifest = published.manifest().map(|manifest| manifest.contents());
        let times = [record.received_at(), record.published_at()];
        Ok(post_view(published.post(), manifest, times))
    }

    /// Verifies the derivation the hub signed for `original`, 33 bytes, the
    /// original of a video or audio block of the post `requested_post`
    /// (storage section 9.2), and returns what a player may load for it: its
    /// playlists and its segments of fragmented MP4. An entry of another
    /// role or media type is left out, so a playlist that names one is
    /// refused.
    ///
    /// It verifies the post again, as [`verify_post`](Self::verify_post)
    /// does, because the derivation counts only against the manifest the
    /// post binds, at the time of this call.
    ///
    /// # Errors
    ///
    /// Those of [`verify_post`](Self::verify_post), then
    /// [`UnknownSource`](ErrorCode::UnknownSource) if no video or audio block
    /// of the post names `original`, or if the derivation is of another
    /// original, [`WrongSigner`](ErrorCode::WrongSigner) if no usable hub
    /// media key signed it, and the errors of storage section 9.2.
    #[expect(
        clippy::too_many_arguments,
        reason = "the inputs of posts section 11 and of storage section 9.2"
    )]
    pub fn verify_derivation(
        &self,
        record: &[u8],
        post: &[u8],
        manifest: &[u8],
        standings: Vec<Vec<u8>>,
        requested_post: &[u8],
        original: &[u8],
        derivation: &[u8],
        system_time: u64,
    ) -> Result<Vec<DerivedObject>> {
        let requested_post =
            ContentId::from_bytes(requested_post).map_err(|_| ErrorCode::InvalidInput)?;
        let original = ContentId::from_bytes(original).map_err(|_| ErrorCode::InvalidInput)?;
        let mut inner = self.lock();
        let now = inner.now(system_time);
        let published = inner.state.verify_published_post(
            record,
            post,
            Some(manifest),
            standings.iter().map(Vec::as_slice),
            Some(&requested_post),
            None,
            now,
        )?;
        let segments = segments_of(published.post().contents().blocks(), original);
        let (Some(segments), Some(manifest)) = (segments, published.manifest()) else {
            return Err(ErrorCode::UnknownSource.into());
        };
        inner.playable(derivation, manifest, (original, segments), now, now)
    }

    /// Verifies the derivations the hub signed for the images of the post
    /// `requested_post`, and returns the smaller versions they list (storage
    /// section 9.4), those of one derivation in its order. A derivation that
    /// fails a check gives none, so its image shows as its original.
    ///
    /// It verifies the post again, once for all of them, as
    /// [`verify_derivation`](Self::verify_derivation) does and for the same
    /// reason.
    ///
    /// # Errors
    ///
    /// Those of [`verify_post`](Self::verify_post), then
    /// [`UnknownSource`](ErrorCode::UnknownSource) for a post without media.
    #[expect(
        clippy::too_many_arguments,
        reason = "the inputs of posts section 11 and of storage section 9.2"
    )]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "bindings pass lists by value"
    )]
    pub fn verify_image_versions(
        &self,
        record: &[u8],
        post: &[u8],
        manifest: &[u8],
        standings: Vec<Vec<u8>>,
        requested_post: &[u8],
        derivations: Vec<Vec<u8>>,
        system_time: u64,
    ) -> Result<Vec<ImageVersion>> {
        let requested_post =
            ContentId::from_bytes(requested_post).map_err(|_| ErrorCode::InvalidInput)?;
        let mut inner = self.lock();
        let now = inner.now(system_time);
        let published = inner.state.verify_published_post(
            record,
            post,
            Some(manifest),
            standings.iter().map(Vec::as_slice),
            Some(&requested_post),
            None,
            now,
        )?;
        let manifest = published.manifest().ok_or(ErrorCode::UnknownSource)?;
        let mut versions = Vec::new();
        for envelope in &derivations {
            let Ok(verified) = inner.derivation(envelope, manifest, now, now) else {
                continue;
            };
            let original = verified.contents().source().to_text();
            for entry in verified.contents().objects() {
                let Some([width, height]) = entry.pixel_size() else {
                    continue;
                };
                let fields = image_fields(entry);
                versions.push(ImageVersion {
                    original: original.clone(),
                    content_id: entry.id().to_text(),
                    size: fields.size,
                    media_type: fields.media_type_code,
                    width: width.get(),
                    height: height.get(),
                    locations: fields.locations,
                });
            }
        }
        Ok(versions)
    }

    /// Verifies the derivation the hub signed for the video of the story
    /// `requested_story`, as [`verify_derivation`](Self::verify_derivation)
    /// does for a post.
    ///
    /// It verifies the story again: as [`verify_story`](Self::verify_story)
    /// does, or, `for_case`, as
    /// [`verify_story_for_case`](Self::verify_story_for_case) does for a
    /// moderator, for whom the clock stands still at the manifest's end.
    ///
    /// # Errors
    ///
    /// Those of these two, then those of
    /// [`verify_derivation`](Self::verify_derivation) after its post, with
    /// [`UnknownSource`](ErrorCode::UnknownSource) for a story that is no
    /// video.
    #[expect(
        clippy::too_many_arguments,
        reason = "the inputs of stories section 9 and of storage section 9.2"
    )]
    pub fn verify_story_derivation(
        &self,
        record: &[u8],
        story: &[u8],
        manifest: &[u8],
        standings: Vec<Vec<u8>>,
        requested_story: &[u8],
        requested_account: &[u8],
        derivation: &[u8],
        system_time: u64,
        for_case: bool,
    ) -> Result<Vec<DerivedObject>> {
        let requested_story =
            ContentId::from_bytes(requested_story).map_err(|_| ErrorCode::InvalidInput)?;
        let requested_account = encoding::account(requested_account)?;
        let mut inner = self.lock();
        let now = inner.now(system_time);
        let answers = standings.iter().map(Vec::as_slice);
        let (id, account) = (Some(&requested_story), Some(&requested_account));
        let (state, manifest) = (&mut inner.state, Some(manifest));
        let published = if for_case {
            state.verify_story_for_case(record, story, manifest, answers, id, account, now)
        } else {
            state.verify_published_story(record, story, manifest, answers, id, account, now)
        }?;
        let (StoryContent::Video { video, .. }, Some(manifest)) =
            (published.story().content(), published.manifest())
        else {
            return Err(ErrorCode::UnknownSource.into());
        };
        let end = manifest.contents().expires_at().filter(|_| for_case);
        let at = end.map_or(now, |end| end.min(now));
        inner.playable(
            derivation,
            manifest,
            (video.original(), MediaType::Mp4),
            now,
            at,
        )
    }

    /// Verifies one published comment from the bytes the hub served, the
    /// one entry point for a viewer (comments section 9): the comment
    /// record, the comment envelope, and the key standing answers the hub
    /// serves beside the page.
    ///
    /// `requested_post` is the post id whose comments the viewer asked
    /// for, 33 bytes. Only what this returns may be shown. Persist the
    /// state afterwards, as for [`verify_post`](Self::verify_post).
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for a requested id of the
    /// wrong length, then the errors of comments section 9 in its order:
    /// [`PublicationMismatch`](ErrorCode::PublicationMismatch) for a record
    /// of another post or another comment, or a comment of another post;
    /// [`WrongSigner`](ErrorCode::WrongSigner) for a signer without
    /// standing that counts at the receipt time; and the envelope and
    /// signature errors of the record and the comment.
    pub fn verify_comment(
        &self,
        record: &[u8],
        comment: &[u8],
        standings: Vec<Vec<u8>>,
        requested_post: &[u8],
        system_time: u64,
    ) -> Result<VerifiedComment> {
        let requested_post =
            ContentId::from_bytes(requested_post).map_err(|_| ErrorCode::InvalidInput)?;
        let mut inner = self.lock();
        let now = inner.now(system_time);
        let published = inner.state.verify_published_comment(
            record,
            comment,
            standings.iter().map(Vec::as_slice),
            Some(&requested_post),
            now,
        )?;
        Ok(comment_view(
            published.comment(),
            Some(published.record().contents().received_at()),
        ))
    }

    /// Verifies a comment of the viewer's own `account`, 16 bytes, which
    /// the hub serves without a record (comments section 9.1).
    /// `received_at` is the hub's unsigned word. Pin the root key with
    /// [`pin_own_root_key`](Self::pin_own_root_key) first: under one the hub
    /// stated, the hub could call its words the account's.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for an account that is not
    /// 16 bytes, then the errors of comments section 9.1.
    pub fn verify_own_comment(
        &self,
        comment: &[u8],
        standings: Vec<Vec<u8>>,
        account: &[u8],
        received_at: u64,
        system_time: u64,
    ) -> Result<VerifiedComment> {
        let account = encoding::account(account)?;
        let mut inner = self.lock();
        let now = inner.now(system_time);
        let verified = inner.state.verify_own_comment(
            comment,
            standings.iter().map(Vec::as_slice),
            &account,
            UnixTime::from_secs(received_at),
            now,
        )?;
        Ok(comment_view(&verified, None))
    }

    /// Verifies one story of an account's list from the bytes the hub
    /// served, the one entry point for a viewer (stories section 9): the
    /// publication record, the story envelope, the manifest envelope for
    /// an image story, and the key standing answers the hub serves beside
    /// the list. `requested_account` is the account whose stories the
    /// viewer asked for, 16 bytes, and `mention` the opening the hub served
    /// beside the story. An opening that does not open the story's commitment
    /// names nobody and is no error (stories section 7.6).
    ///
    /// The story must not have ended by this call's reading of the floor:
    /// it ends at the record's publication time plus 86400 seconds, and the
    /// skew of 300 seconds counts against it (stories section 8). The floor
    /// never goes back, so a clock set back does not make an ended story
    /// live again. Only what this returns may be shown. Persist the state
    /// afterwards, as for [`verify_post`](Self::verify_post).
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for an account of the
    /// wrong length, the errors of stories section 9 in its order:
    /// [`Expired`](ErrorCode::Expired) for a story that ended or a record
    /// published 300 seconds or more after the story's created at,
    /// [`WrongAccount`](ErrorCode::WrongAccount) for a story or record of
    /// another account, [`PublicationMismatch`](ErrorCode::PublicationMismatch)
    /// for a record of other bytes, [`WrongSigner`](ErrorCode::WrongSigner)
    /// for a signer without standing that counts at the receipt time,
    /// [`LastingManifest`](ErrorCode::LastingManifest) for a story with
    /// media whose manifest has no expiry time,
    /// [`UnsupportedBlock`](ErrorCode::UnsupportedBlock) for a story with
    /// a block this version cannot show, and the envelope and signature
    /// errors of the record, the story and the manifest.
    #[expect(
        clippy::too_many_arguments,
        reason = "the inputs of stories section 9, one by one"
    )]
    pub fn verify_story(
        &self,
        record: &[u8],
        story: &[u8],
        manifest: Option<Vec<u8>>,
        standings: Vec<Vec<u8>>,
        requested_account: &[u8],
        mention: Option<Vec<u8>>,
        system_time: u64,
    ) -> Result<VerifiedStory> {
        let requested_account = encoding::account(requested_account)?;
        let mut inner = self.lock();
        let now = inner.now(system_time);
        let published = inner.state.verify_published_story(
            record,
            story,
            manifest.as_deref(),
            standings.iter().map(Vec::as_slice),
            None,
            Some(&requested_account),
            now,
        )?;
        published_story_view(&published, mention.as_deref())
    }

    /// Verifies the story `requested_story`, 33 bytes, that a moderation
    /// case names, for its moderator: as
    /// [`verify_story`](Self::verify_story), but also after the story's
    /// end, with the record's publication time in place of the clock for
    /// the end and the manifest's times (moderation section 3.2). Never
    /// for a reader: what it returns may have ended.
    ///
    /// # Errors
    ///
    /// As [`verify_story`](Self::verify_story), with
    /// [`InvalidInput`](ErrorCode::InvalidInput) for a story id that does
    /// not parse too, [`PublicationMismatch`](ErrorCode::PublicationMismatch)
    /// for another story than the case's, and no
    /// [`Expired`](ErrorCode::Expired) for a story that ended.
    #[expect(
        clippy::too_many_arguments,
        reason = "the inputs of stories section 9, one by one"
    )]
    pub fn verify_story_for_case(
        &self,
        record: &[u8],
        story: &[u8],
        manifest: Option<Vec<u8>>,
        standings: Vec<Vec<u8>>,
        requested_story: &[u8],
        requested_account: &[u8],
        mention: Option<Vec<u8>>,
        system_time: u64,
    ) -> Result<VerifiedStory> {
        let requested_story =
            ContentId::from_bytes(requested_story).map_err(|_| ErrorCode::InvalidInput)?;
        let requested_account = encoding::account(requested_account)?;
        let mut inner = self.lock();
        let now = inner.now(system_time);
        let published = inner.state.verify_story_for_case(
            record,
            story,
            manifest.as_deref(),
            standings.iter().map(Vec::as_slice),
            Some(&requested_story),
            Some(&requested_account),
            now,
        )?;
        published_story_view(&published, mention.as_deref())
    }

    /// Verifies the provider entry `envelope` the hub's directory served
    /// for the provider `provider`, 32 bytes, with the hub directory key
    /// this state holds (directory section 11.5), and returns the
    /// provider's base URLs in order of preference.
    ///
    /// A client fetches an object only from a base URL this returned, for
    /// a provider a verified manifest names as the object's location.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for a provider id that is
    /// not 32 bytes, then the envelope and verification errors of
    /// directory section 11.5:
    /// [`WrongSigner`](ErrorCode::WrongSigner) without a usable directory
    /// key, [`WrongProvider`](ErrorCode::WrongProvider) for the entry of
    /// another provider, and [`Expired`](ErrorCode::Expired) for one past
    /// its freshness bound.
    pub fn verify_provider_entry(
        &self,
        provider: &[u8],
        envelope: &[u8],
        system_time: u64,
    ) -> Result<Vec<String>> {
        let provider = ProviderId::from_bytes(encoding::array(provider)?);
        let signed = SignedProviderEntry::from_bytes(envelope)?;
        let mut inner = self.lock();
        let now = inner.now(system_time);
        let verified = signed.verify(inner.state.keyring(), &provider, now)?;
        Ok(verified.contents().addresses().to_vec())
    }
}

/// What a client shows of a verified story that the hub published.
fn published_story_view(
    published: &PublishedStory,
    mention: Option<&[u8]>,
) -> Result<VerifiedStory> {
    let record = published.publication().contents();
    let manifest = published.manifest().map(|m| m.contents());
    let times = [
        record.received_at(),
        record.published_at(),
        published.expires_at(),
    ];
    let story = (published.id(), published.story());
    story_view(story, manifest, times, mention)
}

/// What a client shows of a verified story, which the hub received, published
/// and ends at these times.
fn story_view(
    (id, contents): (ContentId, &Story),
    manifest: Option<&Manifest>,
    [received_at, published_at, expires_at]: [UnixTime; 3],
    mention: Option<&[u8]>,
) -> Result<VerifiedStory> {
    let content = match contents.content() {
        StoryContent::Text(text) => VerifiedStoryContent::Text {
            text: text.text().to_owned(),
        },
        StoryContent::Image { image, .. } => {
            let entry = manifest
                .and_then(|m| m.object(&image.original()))
                .ok_or(ErrorCode::Unexpected)?;
            let fields = image_fields(entry);
            VerifiedStoryContent::Image(StoryImage {
                manifest_id_text: contents
                    .manifest()
                    .map(|id| id.to_text())
                    .ok_or(ErrorCode::Unexpected)?,
                image_original: image.original().to_text(),
                aspect_ratio: image.aspect_ratio().code(),
                alt_text: image.alt_text().map(str::to_owned),
                image_size: fields.size,
                image_media_type: fields.media_type_code,
                image_locations: fields.locations,
            })
        }
        StoryContent::Video { video, .. } => {
            let block = block_view(&Block::Video(video.clone()), manifest);
            if block.kind != BlockKind::Video {
                return Err(ErrorCode::UnsupportedBlock.into());
            }
            VerifiedStoryContent::Video(block)
        }
    };
    Ok(VerifiedStory {
        story_id_text: id.to_text(),
        account_text: hex(contents.account().as_bytes()),
        created_at: contents.created_at().as_secs(),
        received_at: received_at.as_secs(),
        published_at: published_at.as_secs(),
        expires_at: expires_at.as_secs(),
        language: contents.language().map(|l| l.as_str().to_owned()),
        paid_partnership: contents.paid_partnership(),
        content,
        words: contents.words().map(|words| StoryWords {
            place: words.place().code(),
            text: words.text().to_owned(),
        }),
        mentioned_text: mention
            .and_then(|opening| contents.mentioned(opening))
            .map(|account| hex(account.as_bytes())),
        has_mention: contents.has_mention(),
    })
}

/// What a client shows of a verified comment, with the receipt time of its
/// verified record if it has one.
fn comment_view(
    verified: &ws_protocol::comment::VerifiedComment,
    received_at: Option<UnixTime>,
) -> VerifiedComment {
    let contents = verified.contents();
    VerifiedComment {
        comment_id_text: verified.id().to_text(),
        post_id_text: contents.post().to_text(),
        account_text: hex(contents.account().as_bytes()),
        signer_key_id: verified.signer().as_bytes().to_vec(),
        created_at: contents.created_at().as_secs(),
        received_at: received_at.map(UnixTime::as_secs),
        language: contents.language().map(|l| l.as_str().to_owned()),
        text: contents.text().to_owned(),
    }
}

/// The post `verified` with the times at which the hub received and published
/// it.
pub(super) fn post_view(
    verified: &ws_protocol::post::VerifiedPost,
    manifest: Option<&Manifest>,
    [received_at, published_at]: [UnixTime; 2],
) -> VerifiedPost {
    let contents = verified.contents();
    let blocks = contents.blocks().iter();
    VerifiedPost {
        post_id: verified.id().to_bytes().to_vec(),
        post_id_text: verified.id().to_text(),
        account: contents.account().as_bytes().to_vec(),
        account_text: hex(contents.account().as_bytes()),
        signer_key_id: verified.signer().as_bytes().to_vec(),
        created_at: contents.created_at().as_secs(),
        received_at: received_at.as_secs(),
        published_at: published_at.as_secs(),
        language: contents.language().map(|l| l.as_str().to_owned()),
        paid_partnership: contents.paid_partnership(),
        manifest_id_text: contents.manifest().map(|id| id.to_text()),
        blocks: blocks.map(|block| block_view(block, manifest)).collect(),
    }
}

/// What a viewer shows of `block`. `manifest` is the post's verified
/// manifest: verification checked that it lists each original a block names.
fn block_view(block: &Block, manifest: Option<&Manifest>) -> PostBlock {
    let empty = PostBlock {
        kind: BlockKind::Unsupported,
        type_code: block.kind(),
        text: None,
        image_original: None,
        aspect_ratio: None,
        alt_text: None,
        image_size: None,
        image_media_type: None,
        image_locations: Vec::new(),
        recording_original: None,
        recording_size: None,
        duration_ms: None,
        width: None,
        height: None,
        title: None,
    };
    let entry = |id: &ContentId| manifest.and_then(|m| m.object(id));
    let with_image = |id: Option<ContentId>, block: PostBlock| {
        let fields = id.as_ref().and_then(entry).map(image_fields);
        PostBlock {
            image_original: id.map(|id| id.to_text()),
            image_size: fields.as_ref().map(|f| f.size),
            image_media_type: fields.as_ref().map(|f| f.media_type_code),
            image_locations: fields.map(|f| f.locations).unwrap_or_default(),
            ..block
        }
    };
    // An original of a media type this version does not know makes the whole
    // block one it cannot show (posts section 10.2).
    let known = |ids: [Option<ContentId>; 2]| {
        let mut ids = ids.iter().flatten();
        ids.all(|id| entry(id).is_some_and(ObjectEntry::is_known))
    };
    match block {
        Block::Text(text) => PostBlock {
            kind: BlockKind::Text,
            text: Some(text.text().to_owned()),
            ..empty
        },
        Block::Image(image) => PostBlock {
            kind: BlockKind::Image,
            aspect_ratio: Some(image.aspect_ratio().code()),
            alt_text: image.alt_text().map(str::to_owned),
            ..with_image(Some(image.original()), empty)
        },
        Block::Video(video) if known([Some(video.original()), video.poster()]) => {
            let [width, height] = video.size().map(|side| Some(side.get()));
            PostBlock {
                kind: BlockKind::Video,
                recording_original: Some(video.original().to_text()),
                recording_size: entry(&video.original()).map(ObjectEntry::size),
                duration_ms: Some(video.duration_ms().get()),
                width,
                height,
                alt_text: video.alt_text().map(str::to_owned),
                ..with_image(video.poster(), empty)
            }
        }
        Block::Audio(audio) if known([Some(audio.original()), audio.cover()]) => PostBlock {
            kind: BlockKind::Audio,
            recording_original: Some(audio.original().to_text()),
            recording_size: entry(&audio.original()).map(ObjectEntry::size),
            duration_ms: Some(audio.duration_ms().get()),
            title: Some(audio.title().to_owned()),
            alt_text: audio.alt_text().map(str::to_owned),
            ..with_image(audio.cover(), empty)
        },
        // The app draws a neutral fallback card (posts section 8.2).
        Block::Unsupported(_) | Block::Video(_) | Block::Audio(_) => empty,
    }
}

/// What the verified manifest says of one image.
struct ImageFields {
    size: u64,
    media_type_code: u16,
    locations: Vec<String>,
}

/// The image fields of a verified manifest entry.
fn image_fields(entry: &ObjectEntry) -> ImageFields {
    ImageFields {
        size: entry.size(),
        media_type_code: entry.media_type().code(),
        locations: entry
            .locations()
            .iter()
            .map(|p| hex(p.as_bytes()))
            .collect(),
    }
}

impl fmt::Debug for ViewerState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ViewerState")
            .field("hub", &hex(self.hub.as_bytes()))
            .field("clock_floor", &self.clock_floor())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use core::num::{NonZeroU16, NonZeroU32};

    use ws_protocol::post::{AudioBlock, UnsupportedBlock, VideoBlock};

    use super::*;

    #[test]
    fn a_video_or_a_recording_of_an_unknown_media_type_shows_the_fallback_card_and_nothing_of_it() {
        let id = ContentId::of;
        let (ms, size) = (NonZeroU32::MIN, [NonZeroU16::MIN; 2]);
        let video = VideoBlock::new(id(b"v"), size, ms, Some(id(b"p")), "alt").unwrap();
        let audio = AudioBlock::new(id(b"a"), ms, "title")
            .and_then(|block| block.with_cover(id(b"p"), "alt"))
            .unwrap();
        let entry = |id, code| {
            let media_type = MediaType::from_code(code).unwrap();
            ObjectEntry::new(id, 1, media_type, ObjectRole::Original, vec![]).unwrap()
        };
        let manifest = |recording: u16, image| {
            let entries = vec![
                entry(id(b"v"), recording),
                entry(id(b"a"), recording),
                entry(id(b"p"), image),
            ];
            let account = ws_protocol::AccountId::from_bytes([1; 16]);
            Manifest::new(account, UnixTime::from_secs(0), entries).unwrap()
        };
        let unknown = Block::Unsupported(UnsupportedBlock::new(9, b"later").unwrap());
        for (block, type_code) in [(Block::Video(video), 3), (Block::Audio(audio), 4)] {
            let mut card = block_view(&unknown, None);
            card.type_code = type_code;
            for unknown in [manifest(999, 1), manifest(16, 999)] {
                assert_eq!(block_view(&block, Some(&unknown)), card);
            }
        }
    }
}
