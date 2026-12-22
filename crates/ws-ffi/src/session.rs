//! A device signed in to one account on one hub.

use core::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};

use ws_crypto::SigningKey;
use ws_protocol::comment::Comment;
use ws_protocol::identity::{
    Audience, DEVICE_KEY_ALGORITHM, HttpRequest, RequestSignature, SignOut, SignedDeviceCertificate,
};
use ws_protocol::post::{AspectRatio, ImageBlock};
use ws_protocol::post::{DirectoryAnswers, KeyStatus, LanguageTag, TextBlock};
use ws_protocol::story::{Story, StoryContent};
use ws_protocol::{AccountId, ContentId, KeyId, Manifest, ProviderId, UnixTime, VerifiedManifest};

use crate::encoding::{self, base64url, hex};
use crate::error::{ErrorCode, Result};
use crate::media::{self, DraftImage, PostDraft};
use crate::stored::{self, Kind};
use crate::{
    SignedComment, SignedManifest, SignedPost, SignedStatement, SignedStory, VerifiedComment,
};

/// A device key and the one account and hub it acts for.
///
/// Identity section 6 asks for a separate device key per account, and
/// section 10.2 for the hub's audience in every signed request. A session
/// fixes both when it is made, so a request or post cannot be signed for
/// another account or hub than the one the key belongs to. The device key
/// exists only inside a session: [`generate`](Self::generate) makes it
/// together with the session, after the account id is known.
///
/// The session signs requests, posts and its own sign-out. It cannot sign
/// a certificate or a revocation: that needs the [`RootKey`](crate::RootKey).
///
/// The secret stays inside the handle. Only
/// [`export_for_device_storage`](Self::export_for_device_storage) gives it
/// out, in the stored form of this crate. A successful
/// [`sign_out`](Self::sign_out) drops this handle's device key. Later calls
/// cannot sign with that handle. Delete any stored session copy.
pub struct Session {
    account: AccountId,
    audience: Audience,
    key_id: KeyId,
    verifying_key: Vec<u8>,
    // A lock, not `&mut self`: binding generators hand out shared handles.
    key: Mutex<Option<SigningKey>>,
}

impl Session {
    /// Generates a new device key from the platform's secure random source
    /// for `account` on the hub whose root key is `hub_root_key`.
    ///
    /// `hub_root_key` is the encoded ML-DSA-87 hub root key that ships with
    /// the app. Its key id is the audience of every request the session
    /// signs.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for an account that is not
    /// 16 bytes or a hub root key that does not decode,
    /// [`UnsupportedAlgorithm`](ErrorCode::UnsupportedAlgorithm) for a hub
    /// root key that is not ML-DSA-87, and
    /// [`Randomness`](ErrorCode::Randomness).
    pub fn generate(account: &[u8], hub_root_key: &[u8]) -> Result<Self> {
        let account = encoding::account(account)?;
        let audience = encoding::hub_audience(hub_root_key)?;
        Ok(Self::new(
            account,
            audience,
            SigningKey::generate(DEVICE_KEY_ALGORITHM)?,
        ))
    }

    /// Loads a session from the bytes that
    /// [`export_for_device_storage`](Self::export_for_device_storage)
    /// returned, for the hub whose root key is `hub_root_key`.
    ///
    /// # Errors
    ///
    /// [`WrongKeyKind`](ErrorCode::WrongKeyKind) for the stored form of a
    /// root key, [`StateCorrupt`](ErrorCode::StateCorrupt) for anything else
    /// that is not the stored form of a session,
    /// [`WrongHub`](ErrorCode::WrongHub) if the session belongs to another
    /// hub, and the errors of the hub root key as for
    /// [`generate`](Self::generate).
    pub fn restore(stored: &[u8], hub_root_key: &[u8]) -> Result<Self> {
        let audience = encoding::hub_audience(hub_root_key)?;
        let (prefix, seed) = stored::read(Kind::Session, stored)?;
        let (account, stored_audience) = prefix.split_at(16);
        if stored_audience != audience.as_bytes() {
            return Err(ErrorCode::WrongHub.into());
        }
        Ok(Self::new(
            encoding::account(account)?,
            audience,
            SigningKey::from_random_seed(DEVICE_KEY_ALGORITHM, &seed),
        ))
    }

    fn new(account: AccountId, audience: Audience, key: SigningKey) -> Self {
        Self {
            account,
            audience,
            key_id: KeyId::of(key.verifying_key()),
            verifying_key: key.verifying_key().as_bytes().to_vec(),
            key: Mutex::new(Some(key)),
        }
    }

    fn key(&self) -> Result<MutexGuard<'_, Option<SigningKey>>> {
        // Nothing panics while holding the lock, so a poisoned lock still
        // holds a consistent value.
        let guard = self.key.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.is_none() {
            return Err(ErrorCode::SignedOut.into());
        }
        Ok(guard)
    }

    fn with_key<T>(&self, f: impl FnOnce(&SigningKey) -> Result<T>) -> Result<T> {
        let guard = self.key()?;
        match guard.as_ref() {
            Some(key) => f(key),
            None => Err(ErrorCode::SignedOut.into()),
        }
    }

    /// The session in the stored form of this crate: the device key with
    /// its account and hub, for the device's protected storage and nowhere
    /// else. A device key must not leave its device (identity section 6).
    ///
    /// The returned buffer is the caller's to wipe.
    ///
    /// # Errors
    ///
    /// [`SignedOut`](ErrorCode::SignedOut) after [`sign_out`](Self::sign_out).
    pub fn export_for_device_storage(&self) -> Result<Vec<u8>> {
        self.with_key(|key| {
            let mut prefix = [0u8; 48];
            prefix[..16].copy_from_slice(self.account.as_bytes());
            prefix[16..].copy_from_slice(self.audience.as_bytes());
            Ok(stored::write(Kind::Session, &prefix, key.export_seed()).to_vec())
        })
    }

    /// The account id, 16 bytes.
    pub fn account(&self) -> Vec<u8> {
        self.account.as_bytes().to_vec()
    }

    /// The account id as the hub writes it: 32 lowercase hex digits.
    pub fn account_text(&self) -> String {
        hex(self.account.as_bytes())
    }

    /// The audience: the key id of the hub root key, 32 bytes.
    pub fn audience(&self) -> Vec<u8> {
        self.audience.as_bytes().to_vec()
    }

    /// The encoded ML-DSA-65 device verifying key, tag byte `0x31`
    /// included. The root key certifies it.
    pub fn device_key(&self) -> Vec<u8> {
        self.verifying_key.clone()
    }

    /// The key id of the device key, 32 bytes.
    pub fn device_key_id(&self) -> Vec<u8> {
        self.key_id.as_bytes().to_vec()
    }

    /// Whether the session signed out.
    pub fn is_signed_out(&self) -> bool {
        self.key
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_none()
    }

    /// Signs one API request (identity section 10) and returns the value of
    /// the `Whitespace-Signature` header.
    ///
    /// `path` and `query` are the request target as it is sent: the path
    /// up to the first `?`, not decoded, and the raw query after it without
    /// the `?`, empty if there is none. `body` is the body bytes as sent,
    /// empty if there is none. `device_time` is the device's clock in
    /// seconds since the Unix epoch, possibly corrected by the offset to
    /// the hub's `Date` header (identity section 13). Request acceptance
    /// includes the system-time window and the applicable replay,
    /// key-standing and signature checks.
    ///
    /// Each call draws a new nonce from the platform's secure random
    /// source, so a retry must call this again.
    ///
    /// # Errors
    ///
    /// [`SignedOut`](ErrorCode::SignedOut), the method, path and query
    /// errors of identity sections 10.3 and 10.4
    /// ([`Malformed`](ErrorCode::Malformed),
    /// [`OverLimit`](ErrorCode::OverLimit)), and
    /// [`SigningFailed`](ErrorCode::SigningFailed).
    pub fn sign_request(
        &self,
        method: &str,
        path: &str,
        query: &str,
        body: &[u8],
        device_time: u64,
    ) -> Result<String> {
        let request = HttpRequest::new(method, path, query, body);
        self.with_key(|key| {
            Ok(RequestSignature::sign(
                key,
                self.account,
                &self.audience,
                &request,
                UnixTime::from_secs(device_time),
            )?
            .to_header_value())
        })
    }

    /// As [`sign_request`](Self::sign_request), with a nonce the caller
    /// chose. For the test vectors only.
    #[cfg(test)]
    pub(crate) fn sign_request_with_nonce(
        &self,
        request: &HttpRequest<'_>,
        device_time: u64,
        nonce: [u8; 16],
    ) -> Result<String> {
        self.with_key(|key| {
            Ok(RequestSignature::sign_with_nonce(
                key,
                self.account,
                &self.audience,
                request,
                UnixTime::from_secs(device_time),
                ws_protocol::identity::RequestNonce::from_bytes(nonce),
            )?
            .to_header_value())
        })
    }

    /// Checks that `certificate` is a device certificate of this session's
    /// account, signed by the root key `root_key`, that certifies this
    /// session's device key (identity section 8, steps 1 to 4).
    fn check_own_certificate(
        &self,
        certificate: &[u8],
        root_key: &[u8],
        device_time: u64,
    ) -> Result<()> {
        let root_key =
            encoding::verifying_key(root_key, ws_protocol::identity::ROOT_KEY_ALGORITHM)?;
        let verified = SignedDeviceCertificate::from_bytes(certificate)?.verify(
            &root_key,
            &self.account,
            UnixTime::from_secs(device_time),
        )?;
        if verified.contents().device_key_id() != self.key_id {
            return Err(ErrorCode::WrongSigner.into());
        }
        Ok(())
    }

    /// The JSON body of `POST /identity/accounts`, which creates the
    /// account this session was generated for:
    /// `{"account":"<hex>","certificate":"<base64url>"}`.
    ///
    /// Sign the request with [`sign_request`](Self::sign_request) of this
    /// session: the hub records the certificate only from a request the
    /// certified key signed (identity section 10.8).
    ///
    /// The certificate is checked first against `root_key`, the encoded
    /// root verifying key the account was reserved with, and against this
    /// session's account and device key, at `device_time`. So a
    /// certificate for another key or account fails here and not at the
    /// hub.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) or
    /// [`UnsupportedAlgorithm`](ErrorCode::UnsupportedAlgorithm) for a root
    /// key that is not an ML-DSA-87 verifying key, the verification errors
    /// of identity section 8, and [`WrongSigner`](ErrorCode::WrongSigner)
    /// for a certificate of another device key.
    pub fn create_account_body(
        &self,
        certificate: &[u8],
        root_key: &[u8],
        device_time: u64,
    ) -> Result<String> {
        self.check_own_certificate(certificate, root_key, device_time)?;
        Ok(format!(
            "{{\"account\":\"{}\",\"certificate\":\"{}\"}}",
            self.account_text(),
            base64url(certificate)
        ))
    }

    /// The JSON body of `POST /identity/accounts/{account}/certificates`,
    /// which enrols this session's device key in an existing account:
    /// `{"certificate":"<base64url>"}`. The method verifies the certificate
    /// before returning the body, and the caller signs the request
    /// separately with this session.
    ///
    /// # Errors
    ///
    /// As for [`create_account_body`](Self::create_account_body).
    pub fn add_device_body(
        &self,
        certificate: &[u8],
        root_key: &[u8],
        device_time: u64,
    ) -> Result<String> {
        self.check_own_certificate(certificate, root_key, device_time)?;
        Ok(format!(
            "{{\"certificate\":\"{}\"}}",
            base64url(certificate)
        ))
    }

    /// Signs the media manifest of the originals of `draft` (storage
    /// section 7), each at the provider `provider`, 32 bytes: the hub's
    /// hosted provider, from the grant the hub issued for it. It returns
    /// the envelope, the manifest id and the JSON body of
    /// `PUT /media/manifests/{manifest_id}`.
    ///
    /// The manifest lists each original of the draft's image blocks once,
    /// in block order, and does not expire. Sign it once per draft and
    /// keep the envelope: a resent registration must carry the same bytes,
    /// and [`sign_post`](Self::sign_post) takes them.
    ///
    /// # Errors
    ///
    /// [`SignedOut`](ErrorCode::SignedOut), the first fault of
    /// [`check_post_draft`](crate::check_post_draft),
    /// [`InvalidInput`](ErrorCode::InvalidInput) for a draft without
    /// images or a provider id that is not 32 bytes, and the signing
    /// errors.
    pub fn sign_manifest(
        &self,
        draft: &PostDraft,
        provider: &[u8],
        created_at: u64,
    ) -> Result<SignedManifest> {
        let provider = ProviderId::from_bytes(encoding::array(provider)?);
        let created_at = UnixTime::from_secs(created_at);
        let built = media::build(draft, self.account, created_at, None)?;
        if built.originals.is_empty() {
            return Err(ErrorCode::InvalidInput.into());
        }
        let manifest = Manifest::new(
            self.account,
            created_at,
            media::at_provider(built.originals, provider)?,
        )?;
        let signed = self.with_key(|key| Ok(manifest.sign(key)?))?;
        let envelope = signed.as_bytes().to_vec();
        let id = signed.content_id();
        Ok(SignedManifest {
            manifest_id: id.to_bytes().to_vec(),
            manifest_id_text: id.to_text(),
            body: format!("{{\"manifest\":\"{}\"}}", base64url(&envelope)),
            envelope,
        })
    }

    /// Builds and signs the post of `draft` (posts protocol, section 6)
    /// and returns the envelope, the post id and the JSON body of
    /// `PUT /posts/{post_id}`. This is the one way to sign a post.
    ///
    /// A draft with image blocks needs `manifest`: the envelope
    /// [`sign_manifest`](Self::sign_manifest) of this session returned for
    /// the same originals. The post names it. A draft of text alone takes
    /// `None`. `created_at` is the device's clock.
    ///
    /// The checks of [`check_post_draft`](crate::check_post_draft) run
    /// first, then those of the manifest, then the publish rules against
    /// it.
    ///
    /// # Errors
    ///
    /// [`SignedOut`](ErrorCode::SignedOut), the first fault of
    /// [`check_post_draft`](crate::check_post_draft),
    /// [`InvalidInput`](ErrorCode::InvalidInput) for a manifest given or
    /// missing against the draft, the envelope and verification errors of
    /// the manifest with this session's device key (another signer fails
    /// with [`WrongSigner`](ErrorCode::WrongSigner)),
    /// [`ManifestMismatch`](ErrorCode::ManifestMismatch) for a manifest
    /// that does not list exactly the draft's originals, and the signing
    /// errors.
    pub fn sign_post(
        &self,
        draft: &PostDraft,
        manifest: Option<&[u8]>,
        created_at: u64,
    ) -> Result<SignedPost> {
        let created_at = UnixTime::from_secs(created_at);
        let checked = media::build(draft, self.account, created_at, None)?;
        let manifest = match (manifest, checked.originals.is_empty()) {
            (None, true) => None,
            (Some(bytes), false) => {
                let verified = self.own_manifest(bytes, created_at)?;
                if verified.contents().expires_at().is_some() {
                    return Err(ErrorCode::ExpiringManifest.into());
                }
                Some(verified)
            }
            _ => return Err(ErrorCode::InvalidInput.into()),
        };
        let post = match &manifest {
            None => checked.post,
            Some(verified) => {
                if !media::lists_exactly(verified.contents(), &checked.originals) {
                    return Err(ErrorCode::ManifestMismatch.into());
                }
                media::build(
                    draft,
                    self.account,
                    created_at,
                    Some((verified.id(), verified.contents())),
                )?
                .post
            }
        };
        let signed = self.with_key(|key| Ok(post.sign(key)?))?;
        let envelope = signed.as_bytes().to_vec();
        let id = signed.content_id();
        Ok(SignedPost {
            post_id: id.to_bytes().to_vec(),
            post_id_text: id.to_text(),
            body: format!("{{\"post\":\"{}\"}}", base64url(&envelope)),
            envelope,
        })
    }

    /// Builds and signs a comment on the post `post_id`, 33 bytes
    /// (comments protocol, section 6), and returns the envelope, the
    /// comment id and the JSON body of `PUT /comments/{comment_id}`.
    /// `created_at` is the device's clock.
    ///
    /// The hub's publish rule of comments section 8 runs first, so a text
    /// the hub would refuse is not signed. A comment in place of one the
    /// reviewer sent back is a new comment: sign it here, and name the old
    /// one in the body's `replaces`, outside the signed bytes.
    ///
    /// # Errors
    ///
    /// [`SignedOut`](ErrorCode::SignedOut),
    /// [`InvalidInput`](ErrorCode::InvalidInput) for a post id that is not
    /// 33 bytes, [`Malformed`](ErrorCode::Malformed) for an empty text, a
    /// text that breaks the format rule or a language tag that is not
    /// well-formed, [`OverLimit`](ErrorCode::OverLimit), the publish codes
    /// ([`TooLong`](ErrorCode::TooLong) for more than 2000 grapheme
    /// clusters or 10000 bytes), and the signing errors.
    pub fn sign_comment(
        &self,
        post_id: &[u8],
        text: &str,
        language: Option<String>,
        created_at: u64,
    ) -> Result<SignedComment> {
        let post = ContentId::from_bytes(post_id).map_err(|_| ErrorCode::InvalidInput)?;
        let language = language.as_deref().map(LanguageTag::parse).transpose()?;
        let comment = Comment::new(self.account, post, UnixTime::from_secs(created_at), text)?
            .with_language(language);
        comment.check_publishable()?;
        let signed = self.with_key(|key| Ok(comment.sign(key)?))?;
        let envelope = signed.as_bytes().to_vec();
        let id = signed.content_id();
        Ok(SignedComment {
            comment_id: id.to_bytes().to_vec(),
            comment_id_text: id.to_text(),
            body: format!("{{\"comment\":\"{}\"}}", base64url(&envelope)),
            envelope,
        })
    }

    /// Builds and signs a text story (stories protocol, section 7) and
    /// returns the envelope, the story id and the JSON body of
    /// `PUT /stories/{story_id}`. `created_at` is the device's clock: the
    /// hub publishes the story only while its clock is less than 300
    /// seconds past it, so sign a story when it is sent and sign it anew
    /// after the hub refuses it with `expired`.
    ///
    /// The hub's publish rule (stories section 10, step 3) runs first, so
    /// a text the hub would refuse is not signed.
    ///
    /// # Errors
    ///
    /// [`SignedOut`](ErrorCode::SignedOut),
    /// [`Malformed`](ErrorCode::Malformed) for an empty text, a text that
    /// breaks the format rule or a language tag that is not well-formed,
    /// [`OverLimit`](ErrorCode::OverLimit), the publish codes
    /// ([`TooLong`](ErrorCode::TooLong) for more than 5000 grapheme
    /// clusters), and the signing errors.
    pub fn sign_story(
        &self,
        text: &str,
        language: Option<String>,
        paid_partnership: bool,
        created_at: u64,
    ) -> Result<SignedStory> {
        let language = language.as_deref().map(LanguageTag::parse).transpose()?;
        let content = StoryContent::Text(TextBlock::new(text)?);
        let story = Story::new(self.account, UnixTime::from_secs(created_at), content)?
            .with_language(language)
            .with_paid_partnership(paid_partnership);
        story.check_publishable()?;
        let signed = self.with_key(|key| Ok(story.sign(key)?))?;
        let envelope = signed.as_bytes().to_vec();
        let id = signed.content_id();
        Ok(SignedStory {
            story_id: id.to_bytes().to_vec(),
            story_id_text: id.to_text(),
            body: format!("{{\"story\":\"{}\"}}", base64url(&envelope)),
            envelope,
        })
    }

    /// Signs the media manifest of one original for an image story at the
    /// provider `provider`, 32 bytes: the hub's hosted provider, from the
    /// grant. The manifest expires at `created_at` plus 86400 seconds
    /// (stories section 7.3), so the story's media end with the story.
    ///
    /// `image` names the one original. Sign once per story attempt, keep
    /// the envelope, and pass it to
    /// [`sign_image_story`](Self::sign_image_story). After an `expired`
    /// refusal, sign a new manifest and a new story.
    ///
    /// # Errors
    ///
    /// [`SignedOut`](ErrorCode::SignedOut),
    /// [`InvalidInput`](ErrorCode::InvalidInput) for a content id that is
    /// not 33 bytes, a provider id that is not 32 bytes, or a `created_at`
    /// at which the expiry overflows,
    /// [`Malformed`](ErrorCode::Malformed) for an aspect ratio other than
    /// 9:16, and the signing errors.
    pub fn sign_story_manifest(
        &self,
        image: &DraftImage,
        provider: &[u8],
        created_at: u64,
    ) -> Result<SignedManifest> {
        let provider = ProviderId::from_bytes(encoding::array(provider)?);
        let created_at = UnixTime::from_secs(created_at);
        let expires_secs = created_at
            .as_secs()
            .checked_add(ws_protocol::limits::STORY_LIFETIME_SECS)
            .filter(|&s| s < UnixTime::NEVER.as_secs())
            .ok_or(ErrorCode::InvalidInput)?;
        let expires_at = UnixTime::from_secs(expires_secs);
        let (entry, block) = media::image_entry(image)?;
        require_story_ratio(&block)?;
        let manifest = Manifest::new(
            self.account,
            created_at,
            media::at_provider(vec![entry], provider)?,
        )?
        .with_expiry(expires_at)?;
        let signed = self.with_key(|key| Ok(manifest.sign(key)?))?;
        let envelope = signed.as_bytes().to_vec();
        let id = signed.content_id();
        Ok(SignedManifest {
            manifest_id: id.to_bytes().to_vec(),
            manifest_id_text: id.to_text(),
            body: format!("{{\"manifest\":\"{}\"}}", base64url(&envelope)),
            envelope,
        })
    }

    /// Builds and signs an image story (stories protocol, section 7) and
    /// returns the envelope, the story id and the JSON body of
    /// `PUT /stories/{story_id}`.
    ///
    /// `manifest` is the envelope that
    /// [`sign_story_manifest`](Self::sign_story_manifest) of this session
    /// returned for the same original. It must have an expiry time and
    /// list exactly one original whose content id matches `image`.
    /// `created_at` is the device's clock.
    ///
    /// # Errors
    ///
    /// [`SignedOut`](ErrorCode::SignedOut),
    /// [`InvalidInput`](ErrorCode::InvalidInput) for an image whose
    /// content id is not 33 bytes, the envelope and verification errors
    /// of the manifest,
    /// [`ManifestMismatch`](ErrorCode::ManifestMismatch) for a manifest
    /// that does not list the image's original,
    /// [`LastingManifest`](ErrorCode::LastingManifest) for a manifest
    /// without an expiry time,
    /// [`Expired`](ErrorCode::Expired) for a manifest too old at
    /// `created_at`,
    /// [`Malformed`](ErrorCode::Malformed) for an aspect ratio other than
    /// 9:16, and the signing errors.
    pub fn sign_image_story(
        &self,
        image: &DraftImage,
        manifest: &[u8],
        language: Option<String>,
        paid_partnership: bool,
        created_at: u64,
    ) -> Result<SignedStory> {
        let created_at = UnixTime::from_secs(created_at);
        let (entry, block) = media::image_entry(image)?;
        require_story_ratio(&block)?;
        let verified = self.own_manifest(manifest, created_at)?;
        if verified.contents().expires_at().is_none() {
            return Err(ErrorCode::LastingManifest.into());
        }
        if !media::lists_exactly(verified.contents(), &[entry]) {
            return Err(ErrorCode::ManifestMismatch.into());
        }
        verified.contents().check_publishable(created_at)?;
        let language = language.as_deref().map(LanguageTag::parse).transpose()?;
        let content = StoryContent::Image {
            manifest: verified.id(),
            image: ImageBlock::new(
                block.original(),
                block.aspect_ratio(),
                block.alt_text().unwrap_or(""),
            )?,
        };
        let story = Story::new(self.account, created_at, content)?
            .with_language(language)
            .with_paid_partnership(paid_partnership);
        story.check_publishable()?;
        let signed = self.with_key(|key| Ok(story.sign(key)?))?;
        let envelope = signed.as_bytes().to_vec();
        let id = signed.content_id();
        Ok(SignedStory {
            story_id: id.to_bytes().to_vec(),
            story_id_text: id.to_text(),
            body: format!("{{\"story\":\"{}\"}}", base64url(&envelope)),
            envelope,
        })
    }

    /// Opens a comment envelope this device signed for this account, such
    /// as one the hub serves back in the writer's own list, at
    /// `device_time`. A comment another device of the account signed fails
    /// with [`WrongSigner`](ErrorCode::WrongSigner): this session knows no
    /// other device key.
    ///
    /// # Errors
    ///
    /// The envelope and payload errors of comments section 6,
    /// [`WrongSigner`](ErrorCode::WrongSigner),
    /// [`BadSignature`](ErrorCode::BadSignature),
    /// [`WrongAccount`](ErrorCode::WrongAccount) for a comment of another
    /// account, and [`NotYetValid`](ErrorCode::NotYetValid).
    pub fn open_own_comment(&self, envelope: &[u8], device_time: u64) -> Result<VerifiedComment> {
        let key = encoding::verifying_key(&self.verifying_key, DEVICE_KEY_ALGORITHM)?;
        let directory = DirectoryAnswers::from_hub_records().with_device_key(
            &key,
            self.account,
            KeyStatus::Active,
        );
        let now = UnixTime::from_secs(device_time);
        let verified = ws_protocol::comment::SignedComment::from_bytes(envelope)?.verify(
            &directory,
            &self.account,
            now,
            now,
        )?;
        Ok(crate::viewer::comment_view(&verified, None))
    }

    /// Verifies `bytes` as a manifest this session signed. A device key
    /// acts for one account, so the manifest is this account's.
    fn own_manifest(&self, bytes: &[u8], now: UnixTime) -> Result<VerifiedManifest> {
        let key = encoding::verifying_key(&self.verifying_key, DEVICE_KEY_ALGORITHM)?;
        Ok(ws_protocol::SignedManifest::from_bytes(bytes)?.verify(&key, now)?)
    }

    /// Signs out (identity section 9.2): signs a sign-out with the device
    /// key, then drops the key. It returns the signed envelope and the JSON
    /// body for `POST /identity/accounts/{account}/sign-outs`, whose HTTP
    /// request requires no `Whitespace-Signature` header.
    ///
    /// A successful sign-out drops this handle's device key. Later calls
    /// cannot sign with that handle. Delete any stored session copy. Send
    /// the body to the hub, and resend the same body if the answer is lost.
    /// The sign-out takes effect when the hub records it.
    ///
    /// # Errors
    ///
    /// [`SignedOut`](ErrorCode::SignedOut) if the session signed out
    /// before, and the signing errors. On a signing error the key stays.
    pub fn sign_out(&self, device_time: u64) -> Result<SignedStatement> {
        let mut guard = self.key()?;
        let Some(key) = guard.as_ref() else {
            return Err(ErrorCode::SignedOut.into());
        };
        let signed = SignOut::new(self.account, UnixTime::from_secs(device_time)).sign(key)?;
        // Dropping the key wipes its seed and its expanded form.
        *guard = None;
        let envelope = signed.as_bytes().to_vec();
        let body = format!("{{\"sign_out\":\"{}\"}}", base64url(&envelope));
        Ok(SignedStatement { envelope, body })
    }
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("account", &self.account_text())
            .field("device_key_id", &hex(self.key_id.as_bytes()))
            .field("signed_out", &self.is_signed_out())
            .finish_non_exhaustive()
    }
}

/// Stories require a 9:16 image (stories section 7.2).
fn require_story_ratio(block: &ImageBlock) -> Result<()> {
    if block.aspect_ratio() != AspectRatio::Portrait9x16 {
        return Err(ErrorCode::Malformed.into());
    }
    Ok(())
}

/// The content id of `envelope` as a post id, after checking that it is a
/// post envelope: 66 lowercase hex digits.
pub(crate) fn post_id_of(envelope: &[u8]) -> Result<ContentId> {
    let signed = ws_protocol::post::SignedPost::from_bytes(envelope)?;
    if signed.structure_type_code() != ws_protocol::StructureType::Post.code() {
        return Err(ErrorCode::WrongStructureType.into());
    }
    Ok(signed.content_id())
}
