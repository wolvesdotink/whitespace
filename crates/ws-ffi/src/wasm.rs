//! The `wasm-bindgen` adapter that `packages/crypto` builds and wraps.
//!
//! The adapter checks JavaScript time inputs, marshals values, and wipes
//! temporary Rust storage buffers on normal return. It renames to
//! JavaScript conventions and turns errors into a JavaScript `Error` whose
//! message is the error code and nothing else.
//!
//! Secret bytes. A secret that goes out ([`RootKey::export`],
//! [`Session::export`], [`StaffKey::export`]) is copied into a new
//! JavaScript `Uint8Array` and the Rust buffer is wiped. A secret that
//! comes in ([`RootKey::restore`], [`Session::restore`],
//! [`StaffKey::restore`]) arrives as an owned buffer in WebAssembly memory,
//! which Rust wipes when the call reaches cleanup. The restore glue copies
//! the public hub key first, so a failure converting that argument occurs
//! before the secret is copied into WebAssembly memory. Key derivation can
//! leave seed copies on the WebAssembly stack, and a trap can bypass Rust
//! cleanup. The key itself lives in WebAssembly memory while its handle
//! lives: script on the same origin can read that memory, as it can read
//! any JavaScript value.
//!
//! Times. Every time that goes in or out is whole Unix seconds up to
//! [`MAX_TIME`]. A larger input, such as a reading of `Date.now()` in
//! milliseconds, fails with [`InvalidInput`](ErrorCode::InvalidInput). A
//! protocol time past it, which a stored viewer state or a signed answer
//! can carry, fails the call that would return it with the same code.

use js_sys::Uint8Array;
use wasm_bindgen::prelude::*;
use zeroize::Zeroize;

use crate::{BlockKind, ClientError, ErrorCode};

/// The latest time this adapter accepts: 9999-12-31T23:59:59Z in Unix
/// seconds. A reading of `Date.now()`, which counts milliseconds, has been
/// above it since 1978, so a time in the wrong unit fails here instead of
/// being signed or raising the viewer's floor for good.
const MAX_TIME: f64 = 253_402_300_799.0;

fn js_error(error: ClientError) -> JsError {
    JsError::new(error.code().as_str())
}

type JsResult<T> = core::result::Result<T, JsError>;

fn wrap<T>(result: crate::Result<T>) -> JsResult<T> {
    result.map_err(js_error)
}

/// A time from JavaScript: a whole number of Unix seconds from 0 to
/// [`MAX_TIME`].
fn time(value: f64) -> JsResult<u64> {
    if (0.0..=MAX_TIME).contains(&value) && value.fract() == 0.0 {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the checks above make the cast exact"
        )]
        Ok(value as u64)
    } else {
        Err(js_error(ErrorCode::InvalidInput.into()))
    }
}

/// Converts a protocol timestamp after checking it against the adapter's
/// year-9999 ceiling.
fn number(value: u64) -> JsResult<f64> {
    #[expect(
        clippy::cast_precision_loss,
        reason = "MAX_TIME is below 2^53, so every value it lets through converts exactly"
    )]
    let converted = value as f64;
    if converted <= MAX_TIME {
        Ok(converted)
    } else {
        Err(js_error(ErrorCode::InvalidInput.into()))
    }
}

/// Builds a `DraftImage` from the WebAssembly adapter's arguments.
fn draft_image(
    content_id: Vec<u8>,
    size: f64,
    media_type: u16,
    width: u32,
    height: u32,
    aspect_ratio: u8,
    alt_text: String,
) -> JsResult<crate::DraftImage> {
    Ok(crate::DraftImage {
        content_id,
        size: byte_count(size)?,
        media_type,
        width,
        height,
        aspect_ratio,
        alt_text,
    })
}

/// Copies a secret into a new JavaScript array and wipes the original.
fn secret_out(mut bytes: Vec<u8>) -> Uint8Array {
    let out = Uint8Array::from(bytes.as_slice());
    bytes.zeroize();
    out
}

/// The content id of `data`, 33 bytes.
#[wasm_bindgen(js_name = contentId)]
pub fn content_id(data: &[u8]) -> Vec<u8> {
    crate::content_id(data)
}

/// The content id of `data`, 66 lowercase hex digits.
#[wasm_bindgen(js_name = contentIdText)]
pub fn content_id_text(data: &[u8]) -> String {
    crate::content_id_text(data)
}

/// The post id of a post envelope, 66 lowercase hex digits.
#[wasm_bindgen(js_name = postIdText)]
pub fn post_id_text(envelope: &[u8]) -> JsResult<String> {
    wrap(crate::post_id_text(envelope))
}

/// The audience of the hub whose root key is `hub_root_key`.
#[wasm_bindgen(js_name = hubAudience)]
pub fn hub_audience(hub_root_key: &[u8]) -> JsResult<Vec<u8>> {
    wrap(crate::hub_audience(hub_root_key))
}

/// A count of bytes from JavaScript: a whole number from 0 to 2^53 - 1,
/// the largest a JavaScript number holds exactly.
fn byte_count(value: f64) -> JsResult<u64> {
    const MAX_SAFE: f64 = 9_007_199_254_740_991.0;
    if (0.0..=MAX_SAFE).contains(&value) && value.fract() == 0.0 {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the checks above make the cast exact"
        )]
        Ok(value as u64)
    } else {
        Err(js_error(ErrorCode::InvalidInput.into()))
    }
}

/// A byte count for JavaScript. Object sizes are at most 4 GiB, far below
/// 2^53, so the conversion is exact.
fn byte_number(value: u64) -> f64 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "object sizes are at most 2^32, exact in a double"
    )]
    let converted = value as f64;
    converted
}

/// The media type code of a MIME type, if the protocol names it.
#[wasm_bindgen(js_name = mediaTypeCode)]
pub fn media_type_code(mime: &str) -> Option<u16> {
    crate::media_type_code(mime)
}

/// The MIME type of a media type code, if this version knows it.
#[wasm_bindgen(js_name = mediaTypeMime)]
pub fn media_type_mime(code: u16) -> Option<String> {
    crate::media_type_mime(code)
}

/// The media type codes the hub accepts for originals.
#[wasm_bindgen(js_name = hubImageTypes)]
pub fn hub_image_types() -> Vec<u16> {
    crate::HUB_IMAGE_TYPES.to_vec()
}

/// The largest original, in bytes, the hub accepts: the draft check's limit.
#[wasm_bindgen(js_name = hubImageMaxBytes)]
pub fn hub_image_max_bytes() -> f64 {
    byte_number(crate::HUB_IMAGE_MAX_BYTES)
}

/// The first fault of a draft, or `undefined` if it can be signed.
#[wasm_bindgen(js_name = checkPostDraft)]
pub fn check_post_draft(draft: &PostDraft) -> Option<DraftFault> {
    crate::check_post_draft(&draft.0).map(DraftFault)
}

/// What a person means to publish.
#[wasm_bindgen]
pub struct PostDraft(crate::PostDraft);

#[wasm_bindgen]
impl PostDraft {
    /// An empty draft with the language `language`.
    #[wasm_bindgen(constructor)]
    pub fn new(language: Option<String>) -> PostDraft {
        Self(crate::PostDraft {
            blocks: Vec::new(),
            language,
        })
    }

    /// Adds a text block.
    #[wasm_bindgen(js_name = addText)]
    pub fn add_text(&mut self, text: String) {
        self.0.blocks.push(crate::DraftBlock::Text { text });
    }

    /// Adds an image block.
    #[wasm_bindgen(js_name = addImage)]
    #[expect(clippy::too_many_arguments, reason = "the fields of one image")]
    pub fn add_image(
        &mut self,
        content_id: Vec<u8>,
        size: f64,
        media_type: u16,
        width: u32,
        height: u32,
        aspect_ratio: u8,
        alt_text: String,
    ) -> JsResult<()> {
        self.0.blocks.push(crate::DraftBlock::Image {
            image: crate::DraftImage {
                content_id,
                size: byte_count(size)?,
                media_type,
                width,
                height,
                aspect_ratio,
                alt_text,
            },
        });
        Ok(())
    }
}

/// Why a draft cannot be published.
#[wasm_bindgen]
pub struct DraftFault(crate::DraftFault);

#[wasm_bindgen]
impl DraftFault {
    /// The error code.
    #[wasm_bindgen(getter)]
    pub fn code(&self) -> String {
        self.0.code.as_str().to_owned()
    }

    /// The index of the block at fault, if one is.
    #[wasm_bindgen(getter)]
    pub fn block(&self) -> Option<u32> {
        self.0.block
    }
}

/// Checks downloaded bytes against a content id and size.
#[wasm_bindgen]
pub struct ObjectCheck(crate::ObjectCheck);

#[wasm_bindgen]
impl ObjectCheck {
    /// A check for the object `content_id` of `size` bytes.
    #[wasm_bindgen(constructor)]
    pub fn new(content_id: &[u8], size: f64) -> JsResult<ObjectCheck> {
        wrap(crate::ObjectCheck::new(content_id, byte_count(size)?)).map(Self)
    }

    /// Adds the next piece.
    pub fn update(&self, data: &[u8]) -> JsResult<()> {
        wrap(self.0.update(data))
    }

    /// Bytes accepted so far.
    #[wasm_bindgen(getter)]
    pub fn received(&self) -> f64 {
        byte_number(self.0.received())
    }

    /// Checks the size and hash of everything fed.
    pub fn finish(&self) -> JsResult<()> {
        wrap(self.0.finish())
    }
}

/// Every error code, so the TypeScript side can check its list.
#[wasm_bindgen(js_name = errorCodes)]
pub fn error_codes() -> Vec<String> {
    ErrorCode::ALL
        .iter()
        .map(|c| c.as_str().to_owned())
        .collect()
}

/// An account root key.
#[wasm_bindgen]
pub struct RootKey(crate::RootKey);

#[wasm_bindgen]
impl RootKey {
    /// Generates a new root key.
    pub fn generate() -> JsResult<RootKey> {
        wrap(crate::RootKey::generate()).map(Self)
    }

    /// Loads a root key from its stored form. The buffer is wiped.
    pub fn restore(mut stored: Vec<u8>) -> JsResult<RootKey> {
        let result = crate::RootKey::restore(&stored);
        stored.zeroize();
        wrap(result).map(Self)
    }

    /// The stored form of the secret key.
    #[wasm_bindgen(js_name = exportForDeviceStorage)]
    pub fn export(&self) -> Uint8Array {
        secret_out(self.0.export_for_device_storage())
    }

    /// The encoded verifying key.
    #[wasm_bindgen(js_name = verifyingKey)]
    pub fn verifying_key(&self) -> Vec<u8> {
        self.0.verifying_key()
    }

    /// The key id.
    #[wasm_bindgen(js_name = keyId)]
    pub fn key_id(&self) -> Vec<u8> {
        self.0.key_id()
    }

    /// The body of `POST /identity/reservations`.
    #[wasm_bindgen(js_name = reservationBody)]
    pub fn reservation_body(&self) -> String {
        self.0.reservation_body()
    }

    /// Signs a device certificate.
    #[wasm_bindgen(js_name = certifyDevice)]
    pub fn certify_device(
        &self,
        account: &[u8],
        device_key: &[u8],
        issued_at: f64,
    ) -> JsResult<Vec<u8>> {
        wrap(self.0.certify_device(account, device_key, time(issued_at)?))
    }

    /// Signs a device revocation.
    #[wasm_bindgen(js_name = revokeDevice)]
    pub fn revoke_device(
        &self,
        account: &[u8],
        device_key_id: &[u8],
        signed_at: f64,
    ) -> JsResult<SignedStatement> {
        wrap(
            self.0
                .revoke_device(account, device_key_id, time(signed_at)?),
        )
        .map(SignedStatement::from)
    }

    /// Signs an account deletion.
    #[wasm_bindgen(js_name = deleteAccount)]
    pub fn delete_account(
        &self,
        account: &[u8],
        hub_root_key: &[u8],
        signed_at: f64,
    ) -> JsResult<SignedStatement> {
        wrap(
            self.0
                .delete_account(account, hub_root_key, time(signed_at)?),
        )
        .map(SignedStatement::from)
    }
}

/// The key pair of one account export.
#[wasm_bindgen]
pub struct ExportRequest(crate::ExportRequest);

#[wasm_bindgen]
impl ExportRequest {
    /// A new key pair for the export of `account` from the hub
    /// `hub_root_key`.
    pub fn generate(account: &[u8], hub_root_key: &[u8]) -> JsResult<ExportRequest> {
        wrap(crate::ExportRequest::generate(account, hub_root_key)).map(Self)
    }

    /// The body of `POST /identity/accounts/{account}/export`.
    pub fn body(&self) -> String {
        self.0.body()
    }

    /// Opens the hub's whole answer once and returns the bundle.
    ///
    /// The answer arrives as an owned buffer, which is wiped before the
    /// call returns. The bundle goes out as a new JavaScript array, and
    /// its Rust buffer is wiped: a `Vec<u8>` returned through the glue
    /// would be freed without that.
    pub fn open(
        &self,
        signature: &str,
        mut sealed: Vec<u8>,
        verification_time: f64,
    ) -> JsResult<Uint8Array> {
        let opened =
            time(verification_time).and_then(|time| wrap(self.0.open(signature, &sealed, time)));
        sealed.zeroize();
        opened.map(|bundle| Uint8Array::from(bundle.as_slice()))
    }
}

/// A device key fixed to one account and hub.
#[wasm_bindgen]
pub struct Session(crate::Session);

#[wasm_bindgen]
impl Session {
    /// Generates a device key for `account` on the hub `hub_root_key`.
    pub fn generate(account: &[u8], hub_root_key: &[u8]) -> JsResult<Session> {
        wrap(crate::Session::generate(account, hub_root_key)).map(Self)
    }

    /// Loads a session from its stored form. The buffer is wiped.
    ///
    /// The public hub key comes first. The generated glue copies the
    /// arguments into WebAssembly memory in order and frees the copies
    /// without wiping them if a later conversion throws, so the secret is
    /// the last argument it copies.
    pub fn restore(hub_root_key: &[u8], mut stored: Vec<u8>) -> JsResult<Session> {
        let result = crate::Session::restore(&stored, hub_root_key);
        stored.zeroize();
        wrap(result).map(Self)
    }

    /// The stored form of the session.
    #[wasm_bindgen(js_name = exportForDeviceStorage)]
    pub fn export(&self) -> JsResult<Uint8Array> {
        wrap(self.0.export_for_device_storage()).map(secret_out)
    }

    /// The account id.
    pub fn account(&self) -> Vec<u8> {
        self.0.account()
    }

    /// The account id in hex.
    #[wasm_bindgen(js_name = accountText)]
    pub fn account_text(&self) -> String {
        self.0.account_text()
    }

    /// The audience.
    pub fn audience(&self) -> Vec<u8> {
        self.0.audience()
    }

    /// The encoded device verifying key.
    #[wasm_bindgen(js_name = deviceKey)]
    pub fn device_key(&self) -> Vec<u8> {
        self.0.device_key()
    }

    /// The key id of the device key.
    #[wasm_bindgen(js_name = deviceKeyId)]
    pub fn device_key_id(&self) -> Vec<u8> {
        self.0.device_key_id()
    }

    /// Whether the session signed out.
    #[wasm_bindgen(js_name = isSignedOut)]
    pub fn is_signed_out(&self) -> bool {
        self.0.is_signed_out()
    }

    /// The value of the `Whitespace-Signature` header for one request.
    #[wasm_bindgen(js_name = signRequest)]
    pub fn sign_request(
        &self,
        method: &str,
        path: &str,
        query: &str,
        body: &[u8],
        device_time: f64,
    ) -> JsResult<String> {
        wrap(
            self.0
                .sign_request(method, path, query, body, time(device_time)?),
        )
    }

    /// The body of `POST /identity/accounts`.
    #[wasm_bindgen(js_name = createAccountBody)]
    pub fn create_account_body(
        &self,
        certificate: &[u8],
        root_key: &[u8],
        device_time: f64,
    ) -> JsResult<String> {
        wrap(
            self.0
                .create_account_body(certificate, root_key, time(device_time)?),
        )
    }

    /// The body of `POST /identity/accounts/{account}/certificates`.
    #[wasm_bindgen(js_name = addDeviceBody)]
    pub fn add_device_body(
        &self,
        certificate: &[u8],
        root_key: &[u8],
        device_time: f64,
    ) -> JsResult<String> {
        wrap(
            self.0
                .add_device_body(certificate, root_key, time(device_time)?),
        )
    }

    /// Signs the media manifest of the draft's originals at `provider`.
    #[wasm_bindgen(js_name = signManifest)]
    pub fn sign_manifest(
        &self,
        draft: &PostDraft,
        provider: &[u8],
        created_at: f64,
    ) -> JsResult<SignedManifest> {
        wrap(self.0.sign_manifest(&draft.0, provider, time(created_at)?)).map(SignedManifest)
    }

    /// Signs the post of a draft, naming `manifest` if it has images.
    #[wasm_bindgen(js_name = signPost)]
    pub fn sign_post(
        &self,
        draft: &PostDraft,
        manifest: Option<Vec<u8>>,
        created_at: f64,
    ) -> JsResult<SignedPost> {
        wrap(
            self.0
                .sign_post(&draft.0, manifest.as_deref(), time(created_at)?),
        )
        .map(SignedPost::from)
    }

    /// Signs a comment on a post.
    #[wasm_bindgen(js_name = signComment)]
    pub fn sign_comment(
        &self,
        post_id: &[u8],
        text: &str,
        language: Option<String>,
        created_at: f64,
    ) -> JsResult<SignedComment> {
        wrap(
            self.0
                .sign_comment(post_id, text, language, time(created_at)?),
        )
        .map(SignedComment)
    }

    /// Signs the media manifest of one original for an image story.
    #[wasm_bindgen(js_name = signStoryManifest)]
    #[expect(clippy::too_many_arguments, reason = "the fields of one image")]
    pub fn sign_story_manifest(
        &self,
        content_id: Vec<u8>,
        size: f64,
        media_type: u16,
        width: u32,
        height: u32,
        aspect_ratio: u8,
        alt_text: String,
        provider: &[u8],
        created_at: f64,
    ) -> JsResult<SignedManifest> {
        let image = draft_image(
            content_id,
            size,
            media_type,
            width,
            height,
            aspect_ratio,
            alt_text,
        )?;
        wrap(
            self.0
                .sign_story_manifest(&image, provider, time(created_at)?),
        )
        .map(SignedManifest)
    }

    /// Signs an image story that names the manifest and its original.
    #[wasm_bindgen(js_name = signImageStory)]
    #[expect(clippy::too_many_arguments, reason = "the fields of one image")]
    pub fn sign_image_story(
        &self,
        content_id: Vec<u8>,
        size: f64,
        media_type: u16,
        width: u32,
        height: u32,
        aspect_ratio: u8,
        alt_text: String,
        manifest: &[u8],
        language: Option<String>,
        paid_partnership: bool,
        created_at: f64,
    ) -> JsResult<SignedStory> {
        let image = draft_image(
            content_id,
            size,
            media_type,
            width,
            height,
            aspect_ratio,
            alt_text,
        )?;
        wrap(self.0.sign_image_story(
            &image,
            manifest,
            language,
            paid_partnership,
            time(created_at)?,
        ))
        .map(SignedStory)
    }

    /// Signs a text story.
    #[wasm_bindgen(js_name = signStory)]
    pub fn sign_story(
        &self,
        text: &str,
        language: Option<String>,
        paid_partnership: bool,
        created_at: f64,
    ) -> JsResult<SignedStory> {
        wrap(
            self.0
                .sign_story(text, language, paid_partnership, time(created_at)?),
        )
        .map(SignedStory)
    }

    /// Opens a comment this device signed.
    #[wasm_bindgen(js_name = openOwnComment)]
    pub fn open_own_comment(&self, envelope: &[u8], device_time: f64) -> JsResult<VerifiedComment> {
        VerifiedComment::new(wrap(self.0.open_own_comment(envelope, time(device_time)?))?)
    }

    /// Signs out and drops the device key.
    #[wasm_bindgen(js_name = signOut)]
    pub fn sign_out(&self, device_time: f64) -> JsResult<SignedStatement> {
        wrap(self.0.sign_out(time(device_time)?)).map(SignedStatement::from)
    }
}

/// A staff key.
#[wasm_bindgen]
pub struct StaffKey(crate::StaffKey);

#[wasm_bindgen]
impl StaffKey {
    /// Generates a new staff key.
    pub fn generate() -> JsResult<StaffKey> {
        wrap(crate::StaffKey::generate()).map(Self)
    }

    /// Loads a staff key from its stored form. The buffer is wiped.
    pub fn restore(mut stored: Vec<u8>) -> JsResult<StaffKey> {
        let result = crate::StaffKey::restore(&stored);
        stored.zeroize();
        wrap(result).map(Self)
    }

    /// The stored form of the secret key.
    #[wasm_bindgen(js_name = exportForDeviceStorage)]
    pub fn export(&self) -> Uint8Array {
        secret_out(self.0.export_for_device_storage())
    }

    /// The encoded verifying key in base64url.
    #[wasm_bindgen(js_name = verifyingKeyText)]
    pub fn verifying_key_text(&self) -> String {
        self.0.verifying_key_text()
    }

    /// The key id.
    #[wasm_bindgen(js_name = keyId)]
    pub fn key_id(&self) -> Vec<u8> {
        self.0.key_id()
    }

    /// The value of the `Whitespace-Signature` header for one staff request.
    #[wasm_bindgen(js_name = signRequest)]
    #[expect(
        clippy::too_many_arguments,
        reason = "one argument per part of the request the signature covers"
    )]
    pub fn sign_request(
        &self,
        hub_root_key: &[u8],
        staff: &[u8],
        method: &str,
        path: &str,
        query: &str,
        body: &[u8],
        device_time: f64,
    ) -> JsResult<String> {
        wrap(self.0.sign_request(
            hub_root_key,
            staff,
            method,
            path,
            query,
            body,
            time(device_time)?,
        ))
    }
}

/// The directory state of one viewer.
#[wasm_bindgen]
pub struct ViewerState(crate::ViewerState);

#[wasm_bindgen]
impl ViewerState {
    /// A new state for the hub `hub_root_key`.
    #[wasm_bindgen(constructor)]
    pub fn new(hub_root_key: &[u8]) -> JsResult<ViewerState> {
        wrap(crate::ViewerState::new(hub_root_key)).map(Self)
    }

    /// Loads a stored state. A state that restores in the Rust core must
    /// also have a floor at or below [`MAX_TIME`] to restore through this
    /// adapter; a higher floor fails with
    /// [`InvalidInput`](ErrorCode::InvalidInput).
    pub fn restore(hub_root_key: &[u8], stored: &[u8], system_time: f64) -> JsResult<ViewerState> {
        let state = wrap(crate::ViewerState::restore(
            hub_root_key,
            stored,
            time(system_time)?,
        ))?;
        number(state.clock_floor())?;
        Ok(Self(state))
    }

    /// The stored form of the state.
    #[wasm_bindgen(js_name = exportForDeviceStorage)]
    pub fn export(&self) -> Vec<u8> {
        self.0.export_for_device_storage()
    }

    /// The directory time floor.
    #[wasm_bindgen(js_name = clockFloor)]
    pub fn clock_floor(&self) -> JsResult<f64> {
        number(self.0.clock_floor())
    }

    /// Adds a hub key certificate.
    #[wasm_bindgen(js_name = addHubKeyCertificate)]
    pub fn add_hub_key_certificate(&self, envelope: &[u8], system_time: f64) -> JsResult<()> {
        wrap(self.0.add_hub_key_certificate(envelope, time(system_time)?))
    }

    /// Pins a root key from a root key statement.
    #[wasm_bindgen(js_name = pinRootKey)]
    pub fn pin_root_key(&self, account: &[u8], envelope: &[u8], system_time: f64) -> JsResult<()> {
        wrap(self.0.pin_root_key(account, envelope, time(system_time)?))
    }

    /// Pins the account's own root key.
    #[wasm_bindgen(js_name = pinOwnRootKey)]
    pub fn pin_own_root_key(&self, account: &[u8], root_key: &[u8]) -> JsResult<()> {
        wrap(self.0.pin_own_root_key(account, root_key))
    }

    /// The pinned root key of `account`, if any.
    #[wasm_bindgen(js_name = pinnedRootKey)]
    pub fn pinned_root_key(&self, account: &[u8]) -> JsResult<Option<Vec<u8>>> {
        wrap(self.0.pinned_root_key(account))
    }

    /// Verifies a key standing answer.
    #[wasm_bindgen(js_name = verifyStanding)]
    pub fn verify_standing(&self, envelope: &[u8], system_time: f64) -> JsResult<()> {
        wrap(self.0.verify_standing(envelope, time(system_time)?))
    }

    /// Whether the state knows a revocation of the device key.
    #[wasm_bindgen(js_name = knowsRevocation)]
    pub fn knows_revocation(&self, account: &[u8], device_key_id: &[u8]) -> JsResult<bool> {
        wrap(self.0.knows_revocation(account, device_key_id))
    }

    /// Verifies a provider entry and returns the provider's base URLs.
    #[wasm_bindgen(js_name = verifyProviderEntry)]
    pub fn verify_provider_entry(
        &self,
        provider: &[u8],
        envelope: &[u8],
        system_time: f64,
    ) -> JsResult<Vec<String>> {
        wrap(
            self.0
                .verify_provider_entry(provider, envelope, time(system_time)?),
        )
    }

    /// Verifies a published post.
    #[wasm_bindgen(js_name = verifyPost)]
    #[expect(clippy::too_many_arguments, reason = "the inputs of posts section 11")]
    pub fn verify_post(
        &self,
        record: &[u8],
        post: &[u8],
        manifest: Option<Vec<u8>>,
        standings: Vec<Uint8Array>,
        requested_post: Option<Vec<u8>>,
        requested_account: Option<Vec<u8>>,
        system_time: f64,
    ) -> JsResult<VerifiedPost> {
        let standings = standings.iter().map(Uint8Array::to_vec).collect();
        let verified = wrap(self.0.verify_post(
            record,
            post,
            manifest,
            standings,
            requested_post,
            requested_account,
            time(system_time)?,
        ))?;
        // Each of these times can be up to the clock skew past the viewer's
        // reading, and the creation time is the author's claim.
        Ok(VerifiedPost {
            created_at: number(verified.created_at)?,
            received_at: number(verified.received_at)?,
            published_at: number(verified.published_at)?,
            post: verified,
        })
    }

    /// Verifies a published comment.
    #[wasm_bindgen(js_name = verifyComment)]
    pub fn verify_comment(
        &self,
        record: &[u8],
        comment: &[u8],
        standings: Vec<Uint8Array>,
        requested_post: &[u8],
        system_time: f64,
    ) -> JsResult<VerifiedComment> {
        let standings = standings.iter().map(Uint8Array::to_vec).collect();
        VerifiedComment::new(wrap(self.0.verify_comment(
            record,
            comment,
            standings,
            requested_post,
            time(system_time)?,
        ))?)
    }

    /// Verifies one story of an account's list.
    #[wasm_bindgen(js_name = verifyStory)]
    pub fn verify_story(
        &self,
        record: &[u8],
        story: &[u8],
        manifest: Option<Vec<u8>>,
        standings: Vec<Uint8Array>,
        requested_account: &[u8],
        system_time: f64,
    ) -> JsResult<VerifiedStory> {
        let standings = standings.iter().map(Uint8Array::to_vec).collect();
        VerifiedStory::new(wrap(self.0.verify_story(
            record,
            story,
            manifest,
            standings,
            requested_account,
            time(system_time)?,
        ))?)
    }
}

/// An envelope and the JSON body that carries it.
#[wasm_bindgen]
pub struct SignedStatement(crate::SignedStatement);

impl From<crate::SignedStatement> for SignedStatement {
    fn from(value: crate::SignedStatement) -> Self {
        Self(value)
    }
}

#[wasm_bindgen]
impl SignedStatement {
    /// The envelope.
    #[wasm_bindgen(getter)]
    pub fn envelope(&self) -> Vec<u8> {
        self.0.envelope.clone()
    }

    /// The JSON body.
    #[wasm_bindgen(getter)]
    pub fn body(&self) -> String {
        self.0.body.clone()
    }
}

/// A signed media manifest.
#[wasm_bindgen]
pub struct SignedManifest(crate::SignedManifest);

#[wasm_bindgen]
impl SignedManifest {
    /// The envelope.
    #[wasm_bindgen(getter)]
    pub fn envelope(&self) -> Vec<u8> {
        self.0.envelope.clone()
    }

    /// The manifest id, 33 bytes.
    #[wasm_bindgen(getter, js_name = manifestId)]
    pub fn manifest_id(&self) -> Vec<u8> {
        self.0.manifest_id.clone()
    }

    /// The manifest id in hex.
    #[wasm_bindgen(getter, js_name = manifestIdText)]
    pub fn manifest_id_text(&self) -> String {
        self.0.manifest_id_text.clone()
    }

    /// The JSON body.
    #[wasm_bindgen(getter)]
    pub fn body(&self) -> String {
        self.0.body.clone()
    }
}

/// A signed post.
#[wasm_bindgen]
pub struct SignedPost(crate::SignedPost);

impl From<crate::SignedPost> for SignedPost {
    fn from(value: crate::SignedPost) -> Self {
        Self(value)
    }
}

#[wasm_bindgen]
impl SignedPost {
    /// The envelope.
    #[wasm_bindgen(getter)]
    pub fn envelope(&self) -> Vec<u8> {
        self.0.envelope.clone()
    }

    /// The post id, 33 bytes.
    #[wasm_bindgen(getter, js_name = postId)]
    pub fn post_id(&self) -> Vec<u8> {
        self.0.post_id.clone()
    }

    /// The post id in hex.
    #[wasm_bindgen(getter, js_name = postIdText)]
    pub fn post_id_text(&self) -> String {
        self.0.post_id_text.clone()
    }

    /// The JSON body.
    #[wasm_bindgen(getter)]
    pub fn body(&self) -> String {
        self.0.body.clone()
    }
}

/// A verified post, with its times checked by [`number`].
#[wasm_bindgen]
pub struct VerifiedPost {
    post: crate::VerifiedPost,
    created_at: f64,
    received_at: f64,
    published_at: f64,
}

#[wasm_bindgen]
impl VerifiedPost {
    /// The post id, 33 bytes.
    #[wasm_bindgen(getter, js_name = postId)]
    pub fn post_id(&self) -> Vec<u8> {
        self.post.post_id.clone()
    }

    /// The post id in hex.
    #[wasm_bindgen(getter, js_name = postIdText)]
    pub fn post_id_text(&self) -> String {
        self.post.post_id_text.clone()
    }

    /// The creator's account id.
    #[wasm_bindgen(getter)]
    pub fn account(&self) -> Vec<u8> {
        self.post.account.clone()
    }

    /// The creator's account id in hex.
    #[wasm_bindgen(getter, js_name = accountText)]
    pub fn account_text(&self) -> String {
        self.post.account_text.clone()
    }

    /// The key id of the signing device key.
    #[wasm_bindgen(getter, js_name = signerKeyId)]
    pub fn signer_key_id(&self) -> Vec<u8> {
        self.post.signer_key_id.clone()
    }

    /// When the creator's device says it made the post.
    #[wasm_bindgen(getter, js_name = createdAt)]
    pub fn created_at(&self) -> f64 {
        self.created_at
    }

    /// When the hub first received the post.
    #[wasm_bindgen(getter, js_name = receivedAt)]
    pub fn received_at(&self) -> f64 {
        self.received_at
    }

    /// When the hub published the post.
    #[wasm_bindgen(getter, js_name = publishedAt)]
    pub fn published_at(&self) -> f64 {
        self.published_at
    }

    /// The language tag, if any.
    #[wasm_bindgen(getter)]
    pub fn language(&self) -> Option<String> {
        self.post.language.clone()
    }

    /// Whether the post carries the paid-partnership label.
    #[wasm_bindgen(getter, js_name = paidPartnership)]
    pub fn paid_partnership(&self) -> bool {
        self.post.paid_partnership
    }

    /// The manifest id of a post with media, in hex.
    #[wasm_bindgen(getter, js_name = manifestIdText)]
    pub fn manifest_id_text(&self) -> Option<String> {
        self.post.manifest_id_text.clone()
    }

    /// The blocks, in order.
    #[wasm_bindgen(getter)]
    pub fn blocks(&self) -> Vec<PostBlock> {
        self.post.blocks.iter().cloned().map(PostBlock).collect()
    }
}

/// One block of a verified post.
#[wasm_bindgen]
pub struct PostBlock(crate::PostBlock);

#[wasm_bindgen]
impl PostBlock {
    /// `"text"`, `"image"` or `"unsupported"`.
    #[wasm_bindgen(getter)]
    pub fn kind(&self) -> String {
        match self.0.kind {
            BlockKind::Text => "text",
            BlockKind::Image => "image",
            BlockKind::Unsupported => "unsupported",
        }
        .to_owned()
    }

    /// The block type code.
    #[wasm_bindgen(getter, js_name = typeCode)]
    pub fn type_code(&self) -> u16 {
        self.0.type_code
    }

    /// The text of a text block.
    #[wasm_bindgen(getter)]
    pub fn text(&self) -> Option<String> {
        self.0.text.clone()
    }

    /// The content id of an image's original.
    #[wasm_bindgen(getter, js_name = imageOriginal)]
    pub fn image_original(&self) -> Option<String> {
        self.0.image_original.clone()
    }

    /// The aspect ratio code of an image.
    #[wasm_bindgen(getter, js_name = aspectRatio)]
    pub fn aspect_ratio(&self) -> Option<u8> {
        self.0.aspect_ratio
    }

    /// The alt text of an image.
    #[wasm_bindgen(getter, js_name = altText)]
    pub fn alt_text(&self) -> Option<String> {
        self.0.alt_text.clone()
    }

    /// The size in bytes of an image's original.
    #[wasm_bindgen(getter, js_name = imageSize)]
    pub fn image_size(&self) -> Option<f64> {
        self.0.image_size.map(byte_number)
    }

    /// The media type code of an image's original.
    #[wasm_bindgen(getter, js_name = imageMediaType)]
    pub fn image_media_type(&self) -> Option<u16> {
        self.0.image_media_type
    }

    /// The provider ids of an image's original, in hex.
    #[wasm_bindgen(getter, js_name = imageLocations)]
    pub fn image_locations(&self) -> Vec<String> {
        self.0.image_locations.clone()
    }
}

/// A signed comment.
#[wasm_bindgen]
pub struct SignedComment(crate::SignedComment);

#[wasm_bindgen]
impl SignedComment {
    /// The envelope.
    #[wasm_bindgen(getter)]
    pub fn envelope(&self) -> Vec<u8> {
        self.0.envelope.clone()
    }

    /// The comment id, 33 bytes.
    #[wasm_bindgen(getter, js_name = commentId)]
    pub fn comment_id(&self) -> Vec<u8> {
        self.0.comment_id.clone()
    }

    /// The comment id in hex.
    #[wasm_bindgen(getter, js_name = commentIdText)]
    pub fn comment_id_text(&self) -> String {
        self.0.comment_id_text.clone()
    }

    /// The JSON body.
    #[wasm_bindgen(getter)]
    pub fn body(&self) -> String {
        self.0.body.clone()
    }
}

/// A verified comment, with its times checked by [`number`].
#[wasm_bindgen]
pub struct VerifiedComment {
    comment: crate::VerifiedComment,
    created_at: f64,
    received_at: Option<f64>,
}

impl VerifiedComment {
    fn new(comment: crate::VerifiedComment) -> JsResult<Self> {
        Ok(Self {
            created_at: number(comment.created_at)?,
            received_at: comment.received_at.map(number).transpose()?,
            comment,
        })
    }
}

#[wasm_bindgen]
impl VerifiedComment {
    /// The comment id in hex.
    #[wasm_bindgen(getter, js_name = commentIdText)]
    pub fn comment_id_text(&self) -> String {
        self.comment.comment_id_text.clone()
    }

    /// The post id in hex.
    #[wasm_bindgen(getter, js_name = postIdText)]
    pub fn post_id_text(&self) -> String {
        self.comment.post_id_text.clone()
    }

    /// The writer's account id in hex.
    #[wasm_bindgen(getter, js_name = accountText)]
    pub fn account_text(&self) -> String {
        self.comment.account_text.clone()
    }

    /// The key id of the signing device key.
    #[wasm_bindgen(getter, js_name = signerKeyId)]
    pub fn signer_key_id(&self) -> Vec<u8> {
        self.comment.signer_key_id.clone()
    }

    /// When the writer's device says it made the comment.
    #[wasm_bindgen(getter, js_name = createdAt)]
    pub fn created_at(&self) -> f64 {
        self.created_at
    }

    /// When the hub first received the comment, from its record.
    #[wasm_bindgen(getter, js_name = receivedAt)]
    pub fn received_at(&self) -> Option<f64> {
        self.received_at
    }

    /// The language tag, if any.
    #[wasm_bindgen(getter)]
    pub fn language(&self) -> Option<String> {
        self.comment.language.clone()
    }

    /// The text.
    #[wasm_bindgen(getter)]
    pub fn text(&self) -> String {
        self.comment.text.clone()
    }
}

/// A signed story.
#[wasm_bindgen]
pub struct SignedStory(crate::SignedStory);

#[wasm_bindgen]
impl SignedStory {
    /// The envelope.
    #[wasm_bindgen(getter)]
    pub fn envelope(&self) -> Vec<u8> {
        self.0.envelope.clone()
    }

    /// The story id, 33 bytes.
    #[wasm_bindgen(getter, js_name = storyId)]
    pub fn story_id(&self) -> Vec<u8> {
        self.0.story_id.clone()
    }

    /// The story id in hex.
    #[wasm_bindgen(getter, js_name = storyIdText)]
    pub fn story_id_text(&self) -> String {
        self.0.story_id_text.clone()
    }

    /// The JSON body.
    #[wasm_bindgen(getter)]
    pub fn body(&self) -> String {
        self.0.body.clone()
    }
}

/// A verified story, with its times checked by [`number`].
#[wasm_bindgen]
pub struct VerifiedStory {
    story: crate::VerifiedStory,
    created_at: f64,
    received_at: f64,
    published_at: f64,
    expires_at: f64,
}

impl VerifiedStory {
    fn new(story: crate::VerifiedStory) -> JsResult<Self> {
        Ok(Self {
            created_at: number(story.created_at)?,
            received_at: number(story.received_at)?,
            published_at: number(story.published_at)?,
            expires_at: number(story.expires_at)?,
            story,
        })
    }
}

#[wasm_bindgen]
impl VerifiedStory {
    /// The story id in hex.
    #[wasm_bindgen(getter, js_name = storyIdText)]
    pub fn story_id_text(&self) -> String {
        self.story.story_id_text.clone()
    }

    /// The creator's account id in hex.
    #[wasm_bindgen(getter, js_name = accountText)]
    pub fn account_text(&self) -> String {
        self.story.account_text.clone()
    }

    /// When the creator's device says it made the story.
    #[wasm_bindgen(getter, js_name = createdAt)]
    pub fn created_at(&self) -> f64 {
        self.created_at
    }

    /// When the hub received the story, from its record.
    #[wasm_bindgen(getter, js_name = receivedAt)]
    pub fn received_at(&self) -> f64 {
        self.received_at
    }

    /// When the hub published the story, from its record.
    #[wasm_bindgen(getter, js_name = publishedAt)]
    pub fn published_at(&self) -> f64 {
        self.published_at
    }

    /// When the story ends.
    #[wasm_bindgen(getter, js_name = expiresAt)]
    pub fn expires_at(&self) -> f64 {
        self.expires_at
    }

    /// The language tag, if any.
    #[wasm_bindgen(getter)]
    pub fn language(&self) -> Option<String> {
        self.story.language.clone()
    }

    /// Whether the story carries the paid-partnership label.
    #[wasm_bindgen(getter, js_name = paidPartnership)]
    pub fn paid_partnership(&self) -> bool {
        self.story.paid_partnership
    }

    /// `"text"` or `"image"`.
    #[wasm_bindgen(getter)]
    pub fn kind(&self) -> String {
        match &self.story.content {
            crate::VerifiedStoryContent::Text { .. } => "text".to_owned(),
            crate::VerifiedStoryContent::Image { .. } => "image".to_owned(),
        }
    }

    /// The text of a text story, empty for an image story.
    #[wasm_bindgen(getter)]
    pub fn text(&self) -> String {
        match &self.story.content {
            crate::VerifiedStoryContent::Text { text } => text.clone(),
            crate::VerifiedStoryContent::Image { .. } => String::new(),
        }
    }

    /// The manifest id of an image story, hex.
    #[wasm_bindgen(getter, js_name = manifestIdText)]
    pub fn manifest_id_text(&self) -> Option<String> {
        match &self.story.content {
            crate::VerifiedStoryContent::Text { .. } => None,
            crate::VerifiedStoryContent::Image {
                manifest_id_text, ..
            } => Some(manifest_id_text.clone()),
        }
    }

    /// The content id of an image story's original, hex.
    #[wasm_bindgen(getter, js_name = imageOriginal)]
    pub fn image_original(&self) -> Option<String> {
        match &self.story.content {
            crate::VerifiedStoryContent::Text { .. } => None,
            crate::VerifiedStoryContent::Image { image_original, .. } => {
                Some(image_original.clone())
            }
        }
    }

    /// The aspect ratio code of an image story.
    #[wasm_bindgen(getter, js_name = aspectRatio)]
    pub fn aspect_ratio(&self) -> Option<u8> {
        match &self.story.content {
            crate::VerifiedStoryContent::Text { .. } => None,
            crate::VerifiedStoryContent::Image { aspect_ratio, .. } => Some(*aspect_ratio),
        }
    }

    /// The alt text of an image story.
    #[wasm_bindgen(getter, js_name = altText)]
    pub fn alt_text(&self) -> Option<String> {
        match &self.story.content {
            crate::VerifiedStoryContent::Text { .. } => None,
            crate::VerifiedStoryContent::Image { alt_text, .. } => alt_text.clone(),
        }
    }

    /// The size in bytes of an image story's original.
    #[wasm_bindgen(getter, js_name = imageSize)]
    pub fn image_size(&self) -> Option<f64> {
        match &self.story.content {
            crate::VerifiedStoryContent::Text { .. } => None,
            crate::VerifiedStoryContent::Image { image_size, .. } => Some(byte_number(*image_size)),
        }
    }

    /// The media type code of an image story's original.
    #[wasm_bindgen(getter, js_name = imageMediaType)]
    pub fn image_media_type(&self) -> Option<u16> {
        match &self.story.content {
            crate::VerifiedStoryContent::Text { .. } => None,
            crate::VerifiedStoryContent::Image {
                image_media_type, ..
            } => Some(*image_media_type),
        }
    }

    /// The provider ids of an image story's original, hex.
    #[wasm_bindgen(getter, js_name = imageLocations)]
    pub fn image_locations(&self) -> Vec<String> {
        match &self.story.content {
            crate::VerifiedStoryContent::Text { .. } => Vec::new(),
            crate::VerifiedStoryContent::Image {
                image_locations, ..
            } => image_locations.clone(),
        }
    }
}
