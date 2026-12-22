//! What a viewer keeps to verify what the hub serves.

use core::fmt;
use std::sync::{Mutex, PoisonError};

use ws_crypto::{ContentHash, VerifyingKey};
use ws_protocol::directory::SignedProviderEntry;
use ws_protocol::directory::{DirectoryState, HubKeyring, RootKeyPins, SignedRootKeyStatement};
use ws_protocol::post::Block;
use ws_protocol::story::StoryContent;
use ws_protocol::{
    AccountId, ContentId, KeyId, Manifest, ObjectEntry, ProviderId, TimeFloor, UnixTime,
};

use crate::encoding::{self, hex};
use crate::error::{ErrorCode, Result};
use crate::{
    BlockKind, PostBlock, VerifiedComment, VerifiedPost, VerifiedStory, VerifiedStoryContent,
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
///   certificate it added, every pin, the floor and the revocation
///   evidence. [`export_for_device_storage`](Self::export_for_device_storage)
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
pub struct ViewerState {
    hub: KeyId,
    inner: Mutex<Inner>,
}

struct Inner {
    state: DirectoryState,
    floor: TimeFloor,
    certificates: Vec<Vec<u8>>,
    pins: Vec<(AccountId, Vec<u8>)>,
}

impl Inner {
    /// One reading of the floor for one call.
    fn now(&mut self, system_time: u64) -> UnixTime {
        self.floor.now(UnixTime::from_secs(system_time))
    }
}

const MAGIC: [u8; 4] = *b"wsvs";
const VERSION: u8 = 1;

impl ViewerState {
    /// A new state for the hub whose root key is `hub_root_key`: no hub
    /// working keys, no pins, no evidence, and a floor of 0.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for a key that does not
    /// decode, and [`UnsupportedAlgorithm`](ErrorCode::UnsupportedAlgorithm)
    /// for one that is not ML-DSA-87.
    pub fn new(hub_root_key: &[u8]) -> Result<Self> {
        let root = encoding::hub_root_key(hub_root_key)?;
        Ok(Self::from_parts(
            &root,
            Inner {
                state: DirectoryState::new(HubKeyring::new(&root)?, RootKeyPins::new()),
                floor: TimeFloor::new(UnixTime::from_secs(0)),
                certificates: Vec::new(),
                pins: Vec::new(),
            },
        ))
    }

    fn from_parts(root: &VerifyingKey, inner: Inner) -> Self {
        Self {
            hub: KeyId::of(root),
            inner: Mutex::new(inner),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        // Every method leaves the state consistent before it can fail, so
        // a poisoned lock still holds a consistent value.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Loads a state from the bytes that
    /// [`export_for_device_storage`](Self::export_for_device_storage)
    /// returned, for the hub whose root key is `hub_root_key`.
    ///
    /// Each hub key certificate is verified again with the hub root key,
    /// and the embedded certificate and revocation of each piece of
    /// evidence again against the pins (directory section 10.4). The pins,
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
        let mut pin_list = Vec::with_capacity(parsed.pins.len());
        for (account, key) in &parsed.pins {
            let account = encoding::account(account)?;
            let key = encoding::verifying_key(key, ws_protocol::identity::ROOT_KEY_ALGORITHM)?;
            pins.insert(account, &key)?;
            pin_list.push((account, key.as_bytes().to_vec()));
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
                pins: pin_list,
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
        put_len(&mut out, inner.pins.len());
        for (account, key) in &inner.pins {
            out.extend_from_slice(account.as_bytes());
            put_len(&mut out, key.len());
            out.extend_from_slice(key);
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
    /// names for `account`, or checks it against the pin (directory
    /// section 8.2). `account` is the account the viewer asked about.
    ///
    /// # Errors
    ///
    /// The envelope and verification errors of directory section 11.4,
    /// [`WrongAccount`](ErrorCode::WrongAccount) for a statement about
    /// another account, and [`RootKeyChanged`](ErrorCode::RootKeyChanged)
    /// if another root key is pinned. On an error no pin changes.
    pub fn pin_root_key(&self, account: &[u8], envelope: &[u8], system_time: u64) -> Result<()> {
        let account = encoding::account(account)?;
        let statement = SignedRootKeyStatement::from_bytes(envelope)?;
        let mut inner = self.lock();
        let now = inner.now(system_time);
        let verified = inner.state.pin(&account, &statement, now)?;
        let key = verified.contents().root_key().as_bytes().to_vec();
        if !inner.pins.iter().any(|(a, _)| *a == account) {
            inner.pins.push((account, key));
        }
        Ok(())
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
        let key = encoding::verifying_key(root_key, ws_protocol::identity::ROOT_KEY_ALGORITHM)?;
        let mut inner = self.lock();
        inner.state.pins_mut().insert(account, &key)?;
        if !inner.pins.iter().any(|(a, _)| *a == account) {
            inner.pins.push((account, key.as_bytes().to_vec()));
        }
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

    /// Verifies a key standing answer (directory section 11.3) and keeps
    /// it as revocation evidence if it carries a revocation.
    ///
    /// # Errors
    ///
    /// The envelope and verification errors of directory section 11.3.
    pub fn verify_standing(&self, envelope: &[u8], system_time: u64) -> Result<()> {
        let mut inner = self.lock();
        let now = inner.now(system_time);
        inner.state.verify_standing(envelope, now)?;
        Ok(())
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
        let verified = published.post();
        let contents = verified.contents();
        let manifest = published.manifest().map(|m| m.contents());
        let blocks = contents
            .blocks()
            .iter()
            .map(|b| block_view(b, manifest))
            .collect();
        Ok(VerifiedPost {
            post_id: verified.id().to_bytes().to_vec(),
            post_id_text: verified.id().to_text(),
            account: contents.account().as_bytes().to_vec(),
            account_text: hex(contents.account().as_bytes()),
            signer_key_id: verified.signer().as_bytes().to_vec(),
            created_at: contents.created_at().as_secs(),
            received_at: record.received_at().as_secs(),
            published_at: record.published_at().as_secs(),
            language: contents.language().map(|l| l.as_str().to_owned()),
            paid_partnership: contents.paid_partnership(),
            manifest_id_text: contents.manifest().map(|id| id.to_text()),
            blocks,
        })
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

    /// Verifies one story of an account's list from the bytes the hub
    /// served, the one entry point for a viewer (stories section 9): the
    /// publication record, the story envelope, the manifest envelope for
    /// an image story, and the key standing answers the hub serves beside
    /// the list. `requested_account` is the account whose stories the
    /// viewer asked for, 16 bytes.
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
    /// [`LastingManifest`](ErrorCode::LastingManifest) for an image story
    /// whose manifest has no expiry time,
    /// [`UnsupportedBlock`](ErrorCode::UnsupportedBlock) for a story with
    /// a block this version cannot show, and the envelope and signature
    /// errors of the record, the story and the manifest.
    pub fn verify_story(
        &self,
        record: &[u8],
        story: &[u8],
        manifest: Option<Vec<u8>>,
        standings: Vec<Vec<u8>>,
        requested_account: &[u8],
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
        let record = published.publication().contents();
        let contents = published.story();
        let manifest = published.manifest().map(|m| m.contents());
        let content = match contents.content() {
            StoryContent::Text(text) => VerifiedStoryContent::Text {
                text: text.text().to_owned(),
            },
            StoryContent::Image { image, .. } => {
                let entry = manifest
                    .and_then(|m| m.object(&image.original()))
                    .ok_or(ErrorCode::Unexpected)?;
                let fields = image_fields(entry);
                VerifiedStoryContent::Image {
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
                }
            }
        };
        Ok(VerifiedStory {
            story_id_text: published.id().to_text(),
            account_text: hex(contents.account().as_bytes()),
            created_at: contents.created_at().as_secs(),
            received_at: record.received_at().as_secs(),
            published_at: record.published_at().as_secs(),
            expires_at: published.expires_at().as_secs(),
            language: contents.language().map(|l| l.as_str().to_owned()),
            paid_partnership: contents.paid_partnership(),
            content,
        })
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

/// What a client shows of a verified comment, with the receipt time of its
/// verified record if it has one.
pub(crate) fn comment_view(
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

/// What a viewer shows of `block`. `manifest` is the post's verified
/// manifest: verification checked that it lists each image's original.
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
    };
    match block {
        Block::Text(text) => PostBlock {
            kind: BlockKind::Text,
            text: Some(text.text().to_owned()),
            ..empty
        },
        Block::Image(image) => {
            let entry = manifest.and_then(|m| m.object(&image.original()));
            let fields = entry.map(image_fields);
            PostBlock {
                kind: BlockKind::Image,
                image_original: Some(image.original().to_text()),
                aspect_ratio: Some(image.aspect_ratio().code()),
                alt_text: image.alt_text().map(str::to_owned),
                image_size: fields.as_ref().map(|f| f.size),
                image_media_type: fields.as_ref().map(|f| f.media_type_code),
                image_locations: fields.map(|f| f.locations).unwrap_or_default(),
                ..empty
            }
        }
        // An unknown block: the app draws a neutral fallback card (posts
        // section 7).
        Block::Unsupported(_) => empty,
    }
}

/// The fields of one image that the verified manifest holds.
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

// The stored form. Local storage, not a protocol structure:
//
// | Bytes | Field |
// |-------|-------|
// | 4 | magic, ASCII `wsvs` |
// | 1 | version, 1 |
// | 32 | key id of the hub root key |
// | 8 | the floor, big-endian seconds |
// | 4 + ... | the hub key certificates: a count, then each as a length and its bytes |
// | 4 + ... | the pins: a count, then each as 16 account bytes, a length and the root key |
// | 4 + ... | the revocation evidence records of `DirectoryState::revocation_evidence` |
// | 32 | BLAKE3 of everything before it |
//
// Counts and lengths are big-endian `u32`.

fn put_len(out: &mut Vec<u8>, len: usize) {
    // Every list and item is far below 4 GiB: envelopes are at most
    // `MAX_ENVELOPE_LEN`, and lists grow by one per verified item.
    let len = u32::try_from(len).unwrap_or(u32::MAX);
    out.extend_from_slice(&len.to_be_bytes());
}

fn write_list<'a>(out: &mut Vec<u8>, items: impl ExactSizeIterator<Item = &'a [u8]>) {
    put_len(out, items.len());
    for item in items {
        put_len(out, item.len());
        out.extend_from_slice(item);
    }
}

struct Stored<'a> {
    hub: [u8; 32],
    floor: u64,
    certificates: Vec<&'a [u8]>,
    pins: Vec<(&'a [u8], &'a [u8])>,
    evidence: Vec<&'a [u8]>,
}

struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.rest.len() < n {
            return Err(ErrorCode::StateCorrupt.into());
        }
        let (head, tail) = self.rest.split_at(n);
        self.rest = tail;
        Ok(head)
    }

    fn len(&mut self) -> Result<usize> {
        let bytes: [u8; 4] = encoding::array(self.take(4)?)?;
        usize::try_from(u32::from_be_bytes(bytes)).map_err(|_| ErrorCode::StateCorrupt.into())
    }

    fn list(&mut self) -> Result<Vec<&'a [u8]>> {
        let count = self.len()?;
        // Each item takes at least its 4 length bytes, which bounds the
        // count by what is left before memory is spent on it.
        if count > self.rest.len() / 4 {
            return Err(ErrorCode::StateCorrupt.into());
        }
        let mut items = Vec::with_capacity(count);
        for _ in 0..count {
            let len = self.len()?;
            items.push(self.take(len)?);
        }
        Ok(items)
    }
}

impl<'a> Stored<'a> {
    fn parse(bytes: &'a [u8]) -> Result<Self> {
        let corrupt = || ErrorCode::StateCorrupt.into();
        let body_len = bytes.len().checked_sub(32).ok_or_else(corrupt)?;
        let (body, checksum) = bytes.split_at(body_len);
        if ContentHash::of(body).as_bytes().as_slice() != checksum {
            return Err(corrupt());
        }
        let mut r = Reader { rest: body };
        if r.take(4)? != MAGIC || r.take(1)? != [VERSION] {
            return Err(corrupt());
        }
        let hub = encoding::array(r.take(32)?)?;
        let floor = u64::from_be_bytes(encoding::array(r.take(8)?)?);
        let certificates = r.list()?;
        let pin_count = r.len()?;
        if pin_count > r.rest.len() / 20 {
            return Err(corrupt());
        }
        let mut pins = Vec::with_capacity(pin_count);
        for _ in 0..pin_count {
            let account = r.take(16)?;
            let len = r.len()?;
            pins.push((account, r.take(len)?));
        }
        let evidence = r.list()?;
        if !r.rest.is_empty() {
            return Err(corrupt());
        }
        Ok(Self {
            hub,
            floor,
            certificates,
            pins,
            evidence,
        })
    }
}
