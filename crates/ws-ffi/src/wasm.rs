//! The `wasm-bindgen` adapter that `packages/crypto` builds and wraps.
//!
//! The adapter checks JavaScript time inputs, marshals values, and wipes
//! temporary Rust storage buffers on normal return. It renames to
//! JavaScript conventions and turns errors into a JavaScript `Error` whose
//! message is the error code and nothing else.
//!
//! Secret bytes. A secret that goes out ([`RootKey::export`],
//! [`RootKey::phrase`], [`Session::export`], [`StaffKey::export`]) is
//! copied into a new JavaScript `Uint8Array` and the Rust buffer is wiped.
//! A phrase that comes in ([`RootKey::from_phrase`]) is a JavaScript
//! string, which nobody can wipe; Rust wipes its own copy. Any other
//! secret that comes in ([`RootKey::restore`], [`Session::restore`],
//! [`StaffKey::restore`], [`openers::Opener::from_secret`]) arrives as an owned buffer in WebAssembly memory,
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

mod approval;
mod messenger;
mod openers;
mod recovery;
mod results;

use js_sys::Uint8Array;
use wasm_bindgen::prelude::*;
use ws_video::convert::{Encoded, EncodedPicture, SourcePicture};
use ws_video::{ColourDesc, Rotation};
use zeroize::Zeroize;

use self::results::{
    CleanFile, CleanVideo, CollaborationTerms, DerivedObject, HeldBackupKey, ImageVersion,
    SignedComment, SignedManifest, SignedPost, SignedStatement, SignedStory, VerifiedComment,
    VerifiedFigures, VerifiedPost, VerifiedStory, VerifiedTermsSignature,
};
use crate::{ClientError, ErrorCode};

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

/// The SHA-256 of `data`, 64 lowercase hex digits.
#[wasm_bindgen(js_name = sha256Text)]
pub fn sha256_text(data: &[u8]) -> String {
    crate::sha256_text(data)
}

/// The post id of a post envelope, 66 lowercase hex digits.
#[wasm_bindgen(js_name = postIdText)]
pub fn post_id_text(envelope: &[u8]) -> JsResult<String> {
    wrap(crate::post_id_text(envelope))
}

/// Reads one version of the terms of a collaboration.
#[wasm_bindgen(js_name = readTerms)]
pub fn read_terms(terms: &[u8]) -> JsResult<CollaborationTerms> {
    wrap(crate::read_terms(terms)).map(CollaborationTerms)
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

/// A byte count or a duration for JavaScript. Object sizes and durations in
/// seconds are at most 2^32, so also in milliseconds the conversion is exact.
fn byte_number(value: u64) -> f64 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "at most 2^32 thousands, exact in a double"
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
    /// An empty draft with the language `language`, and the
    /// paid-partnership label if `paid_partnership`.
    #[wasm_bindgen(constructor)]
    pub fn new(language: Option<String>, paid_partnership: bool) -> PostDraft {
        Self(crate::PostDraft {
            blocks: Vec::new(),
            language,
            paid_partnership,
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

    /// Adds a video block with its poster.
    #[wasm_bindgen(js_name = addVideo)]
    #[expect(clippy::too_many_arguments, reason = "the fields of one video")]
    pub fn add_video(
        &mut self,
        content_id: Vec<u8>,
        size: f64,
        width: u32,
        height: u32,
        duration_millis: u32,
        alt_text: String,
        poster: Vec<u8>,
        poster_size: f64,
    ) -> JsResult<()> {
        self.0.blocks.push(crate::DraftBlock::Video {
            video: crate::DraftVideo {
                content_id,
                size: byte_count(size)?,
                width,
                height,
                duration_millis,
                alt_text,
                poster,
                poster_size: byte_count(poster_size)?,
            },
        });
        Ok(())
    }

    /// Adds an audio block, whose cover is given by its content id or not
    /// at all.
    #[wasm_bindgen(js_name = addSound)]
    #[expect(clippy::too_many_arguments, reason = "the fields of one sound")]
    pub fn add_sound(
        &mut self,
        content_id: Vec<u8>,
        size: f64,
        duration_millis: u32,
        title: String,
        cover: Option<Vec<u8>>,
        cover_size: f64,
        cover_alt_text: String,
    ) -> JsResult<()> {
        let cover_size = byte_count(cover_size)?;
        let cover = cover.map(|content_id| crate::DraftCover {
            content_id,
            size: cover_size,
            alt_text: cover_alt_text,
        });
        self.0.blocks.push(crate::DraftBlock::Sound {
            sound: crate::DraftSound {
                content_id,
                size: byte_count(size)?,
                duration_millis,
                title,
                cover,
            },
        });
        Ok(())
    }
}

impl PostDraft {
    /// The video that is the draft's one block.
    fn one_video(&self) -> JsResult<&crate::DraftVideo> {
        match self.0.blocks.as_slice() {
            [crate::DraftBlock::Video { video }] => Ok(video),
            _ => wrap(Err(ErrorCode::InvalidInput.into())),
        }
    }
}

/// The code of what is wrong with the words of a story, or `undefined`.
#[wasm_bindgen(js_name = storyWordsFault)]
pub fn story_words_fault(place: u8, text: String) -> Option<String> {
    let fault = crate::story_words_fault(&crate::StoryWords { place, text });
    fault.map(|code| code.as_str().to_owned())
}

/// What a person adds to a story beside its content.
#[wasm_bindgen]
pub struct StoryDraft(crate::StoryDraft);

#[wasm_bindgen]
impl StoryDraft {
    /// A draft with the language `language`, and the paid-partnership label if
    /// `paid_partnership`.
    #[wasm_bindgen(constructor)]
    pub fn new(language: Option<String>, paid_partnership: bool) -> StoryDraft {
        Self(crate::StoryDraft {
            language,
            paid_partnership,
            ..crate::StoryDraft::default()
        })
    }

    /// Puts words on the picture.
    #[wasm_bindgen(js_name = setWords)]
    pub fn set_words(&mut self, place: u8, text: String) {
        self.0.words = Some(crate::StoryWords { place, text });
    }

    /// Mentions an account, 16 bytes.
    #[wasm_bindgen(js_name = setMention)]
    pub fn set_mention(&mut self, account: Vec<u8>) {
        self.0.mention = Some(account);
    }

    /// Makes it the draft of a part of a collaboration.
    #[wasm_bindgen(js_name = setForApproval)]
    pub fn set_for_approval(&mut self) {
        self.0.for_approval = true;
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

#[wasm_bindgen(typescript_custom_section)]
const COPY_HOST: &str = "
/** The two files of a clean copy. A method that throws has failed. */
export interface CopyHost {
  readonly sourceLength: number;
  readSource(offset: number, length: number): Uint8Array;
  /** `piece` is a view into the memory of the module, valid during the call. */
  writeCopy(piece: Uint8Array): void;
}
";

#[wasm_bindgen]
extern "C" {
    /// The host of a clean copy in JavaScript.
    #[wasm_bindgen(typescript_type = "CopyHost")]
    pub type CopyHost;

    #[wasm_bindgen(method, getter, js_name = sourceLength)]
    fn source_length(this: &CopyHost) -> f64;

    #[wasm_bindgen(method, catch, js_name = readSource)]
    fn read_source(this: &CopyHost, offset: f64, length: u32) -> Result<Uint8Array, JsValue>;

    #[wasm_bindgen(method, catch, js_name = writeCopy)]
    fn write_copy(this: &CopyHost, piece: &[u8]) -> Result<(), JsValue>;
}

struct Host {
    files: CopyHost,
    source_len: u64,
}

impl Host {
    fn new(files: CopyHost) -> JsResult<Self> {
        let source_len = byte_count(files.source_length())?;
        Ok(Self { files, source_len })
    }
}

impl crate::CopyHost for Host {
    fn source_len(&self) -> u64 {
        self.source_len
    }

    fn read_source(&self, offset: u64, length: u32) -> Option<Vec<u8>> {
        let bytes = self.files.read_source(byte_number(offset), length);
        bytes.ok().map(|bytes| bytes.to_vec())
    }

    fn write_copy(&self, piece: &[u8]) -> bool {
        self.files.write_copy(piece).is_ok()
    }
}

/// Writes the clean copy of the video in `files`.
#[wasm_bindgen(js_name = cleanVideo)]
pub fn clean_video(files: CopyHost, max_duration_secs: u32) -> JsResult<CleanVideo> {
    let made = crate::clean_video(&Host::new(files)?, max_duration_secs);
    made.map(CleanVideo)
        .map_err(|refusal| JsError::new(refusal.as_str()))
}

/// What a decoder needs of a video that no clean copy can hold. The lists have
/// one entry for each picture, in the order of decoding.
#[wasm_bindgen]
pub struct VideoSource(ws_video::convert::Source);

#[wasm_bindgen]
impl VideoSource {
    /// The codec, as `VideoDecoderConfig` takes it.
    #[wasm_bindgen(getter)]
    pub fn codec(&self) -> String {
        self.0.codec.clone()
    }

    /// The `description` of a `VideoDecoderConfig`.
    #[wasm_bindgen(getter)]
    pub fn description(&self) -> Vec<u8> {
        self.0.description.clone()
    }

    /// The width that shows, before the picture is turned.
    #[wasm_bindgen(getter)]
    pub fn width(&self) -> u32 {
        self.0.width
    }

    /// The height, as the width.
    #[wasm_bindgen(getter)]
    pub fn height(&self) -> u32 {
        self.0.height
    }

    /// Whether a player turns the picture onto its side.
    #[wasm_bindgen(getter, js_name = onItsSide)]
    pub fn on_its_side(&self) -> bool {
        matches!(self.0.rotation, Rotation::Cw90 | Rotation::Cw270)
    }

    /// Whether a colour has more than 8 bits.
    #[wasm_bindgen(getter)]
    pub fn deep(&self) -> bool {
        self.0.deep
    }

    /// The colours that the file states beside the pictures, as in `EncodedVideo`.
    #[wasm_bindgen(getter)]
    pub fn colour(&self) -> Vec<u16> {
        let codes = self.0.colour.map(|colour| {
            let full = colour.full_range.unwrap_or_default().into();
            vec![colour.primaries, colour.transfer, colour.matrix, full]
        });
        codes.unwrap_or_default()
    }

    /// How long it plays, in microseconds.
    #[wasm_bindgen(getter)]
    pub fn micros(&self) -> f64 {
        byte_number(self.0.micros)
    }

    /// Where each picture starts in the file.
    #[wasm_bindgen(getter)]
    pub fn places(&self) -> Vec<f64> {
        self.0.pictures.iter().map(|p| byte_number(p.at)).collect()
    }

    /// How many bytes each has.
    #[wasm_bindgen(getter)]
    pub fn sizes(&self) -> Vec<u32> {
        self.0.pictures.iter().map(|p| p.size).collect()
    }

    /// When each is shown, in microseconds. Below 0 for one that only others need.
    #[wasm_bindgen(getter)]
    pub fn times(&self) -> Vec<f64> {
        let time = |picture: &SourcePicture| {
            let time = byte_number(picture.micros.unsigned_abs());
            if picture.micros < 0 { -time } else { time }
        };
        self.0.pictures.iter().map(time).collect()
    }

    /// 1 for each where decoding can start, and 0 for the others.
    #[wasm_bindgen(getter)]
    pub fn keys(&self) -> Vec<u8> {
        self.0.pictures.iter().map(|p| p.key.into()).collect()
    }
}

/// Reads what a decoder needs of the video in `files`.
#[wasm_bindgen(js_name = videoSource)]
pub fn video_source(files: CopyHost, max_duration_secs: u32) -> JsResult<VideoSource> {
    let read = crate::video_source(&Host::new(files)?, max_duration_secs);
    read.map(VideoSource)
        .map_err(|refusal| JsError::new(refusal.as_str()))
}

#[wasm_bindgen(typescript_custom_section)]
const ENCODED_VIDEO: &str = "
/** The pictures that an encoder made of a video, which lie behind it in `CopyHost`. */
export interface EncodedVideo {
  readonly sourceLength: number;
  /** The `description` of the encoder's `decoderConfig`. */
  readonly description: Uint8Array;
  readonly width: number;
  readonly height: number;
  /** The codes of primaries, transfer and matrix, and 1 for the full range. Empty if not known. */
  readonly colour: Uint16Array;
  readonly sizes: Uint32Array;
  /** When each is shown, in microseconds. */
  readonly times: Float64Array;
}
";

#[wasm_bindgen]
extern "C" {
    /// The pictures an encoder made, in JavaScript.
    #[wasm_bindgen(typescript_type = "EncodedVideo")]
    pub type EncodedVideo;

    #[wasm_bindgen(method, getter, js_name = sourceLength)]
    fn source_length(this: &EncodedVideo) -> f64;
    #[wasm_bindgen(method, getter)]
    fn description(this: &EncodedVideo) -> Vec<u8>;
    #[wasm_bindgen(method, getter)]
    fn width(this: &EncodedVideo) -> u32;
    #[wasm_bindgen(method, getter)]
    fn height(this: &EncodedVideo) -> u32;
    #[wasm_bindgen(method, getter)]
    fn colour(this: &EncodedVideo) -> Vec<u16>;
    #[wasm_bindgen(method, getter)]
    fn sizes(this: &EncodedVideo) -> Vec<u32>;
    #[wasm_bindgen(method, getter)]
    fn times(this: &EncodedVideo) -> Vec<f64>;
}

/// Writes the clean copy of a converted video.
#[wasm_bindgen(js_name = convertedVideo)]
pub fn converted_video(
    files: CopyHost,
    video: &EncodedVideo,
    max_duration_secs: u32,
) -> JsResult<CleanVideo> {
    let pictures = video.sizes().into_iter().zip(video.times());
    let pictures = pictures.map(|(size, time)| {
        let micros = byte_count(time)?;
        Ok(EncodedPicture { size, micros })
    });
    let colour = match video.colour()[..] {
        [primaries, transfer, matrix, full] => Some(ColourDesc {
            primaries,
            transfer,
            matrix,
            full_range: Some(full == 1),
        }),
        _ => None,
    };
    let encoded = Encoded {
        description: video.description(),
        width: video.width(),
        height: video.height(),
        colour,
        pictures: pictures.collect::<JsResult<_>>()?,
    };
    let source_len = byte_count(video.source_length())?;
    let made = crate::converted_video(&Host::new(files)?, source_len, &encoded, max_duration_secs);
    made.map(CleanVideo)
        .map_err(|refusal| JsError::new(refusal.as_str()))
}

/// Writes the clean copy of the sound in `files`.
#[wasm_bindgen(js_name = cleanSound)]
pub fn clean_sound(files: CopyHost) -> JsResult<CleanFile> {
    let made = crate::clean_sound(&Host::new(files)?);
    made.map(CleanFile)
        .map_err(|refusal| JsError::new(refusal.as_str()))
}

/// Every error code, so the TypeScript side can check its list.
#[wasm_bindgen(js_name = errorCodes)]
pub fn error_codes() -> Vec<String> {
    ErrorCode::ALL
        .iter()
        .map(|c| c.as_str().to_owned())
        .collect()
}

/// Why a text is not a recovery phrase.
#[wasm_bindgen]
pub struct PhraseFault(crate::PhraseFault);

#[wasm_bindgen]
impl PhraseFault {
    /// `wrong_word`, `wrong_count` or `wrong_checksum`.
    #[wasm_bindgen(getter)]
    pub fn kind(&self) -> String {
        match self.0 {
            crate::PhraseFault::WrongWord { .. } => "wrong_word",
            crate::PhraseFault::WrongCount => "wrong_count",
            crate::PhraseFault::WrongChecksum => "wrong_checksum",
        }
        .to_owned()
    }

    /// Where the first wrong word stands, from 1.
    #[wasm_bindgen(getter)]
    pub fn position(&self) -> Option<u32> {
        match self.0 {
            crate::PhraseFault::WrongWord { position } => Some(position),
            crate::PhraseFault::WrongCount | crate::PhraseFault::WrongChecksum => None,
        }
    }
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

    /// The root key of a recovery phrase. Throws the [`PhraseFault`]. The
    /// buffer is wiped.
    #[wasm_bindgen(js_name = fromPhrase)]
    pub fn from_phrase(mut phrase: String) -> Result<RootKey, PhraseFault> {
        let result = crate::RootKey::from_phrase(&phrase);
        phrase.zeroize();
        result.map(Self).map_err(PhraseFault)
    }

    /// The recovery phrase, in ASCII. Bytes, because the glue would free a
    /// returned string without wiping it.
    pub fn phrase(&self) -> Uint8Array {
        Uint8Array::from(self.0.phrase().as_bytes())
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

    /// Signs that this root key takes the place of the lost `old_root_key`.
    #[expect(clippy::too_many_arguments, reason = "the fields of a replacement")]
    #[wasm_bindgen(js_name = replaceLost)]
    pub fn replace_lost(
        &self,
        account: &[u8],
        hub_root_key: &[u8],
        old_root_key: &[u8],
        previous_change: Option<Vec<u8>>,
        keep: Vec<Uint8Array>,
        end: Vec<Uint8Array>,
        signed_at: f64,
    ) -> JsResult<Vec<u8>> {
        wrap(self.0.replace_lost(
            account,
            hub_root_key,
            old_root_key,
            previous_change,
            keep.iter().map(Uint8Array::to_vec).collect(),
            end.iter().map(Uint8Array::to_vec).collect(),
            time(signed_at)?,
        ))
    }

    /// Signs a root key change to `new_root_key`.
    #[expect(clippy::too_many_arguments, reason = "the fields of a change")]
    pub fn change(
        &self,
        account: &[u8],
        hub_root_key: &[u8],
        new_root_key: &RootKey,
        previous_change: Option<Vec<u8>>,
        keep: Vec<Uint8Array>,
        end: Vec<Uint8Array>,
        signed_at: f64,
    ) -> JsResult<Vec<u8>> {
        wrap(self.0.change(
            account,
            hub_root_key,
            &new_root_key.0,
            previous_change,
            keep.iter().map(Uint8Array::to_vec).collect(),
            end.iter().map(Uint8Array::to_vec).collect(),
            time(signed_at)?,
        ))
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

    /// The public half of the backup key pair.
    #[wasm_bindgen(js_name = backupKey)]
    pub fn backup_key(&self) -> JsResult<Vec<u8>> {
        wrap(self.0.backup_key())
    }

    /// Signs the backup key statement.
    #[wasm_bindgen(js_name = signBackupKey)]
    pub fn sign_backup_key(
        &self,
        account: &[u8],
        number: u32,
        signed_at: f64,
    ) -> JsResult<SignedStatement> {
        wrap(self.0.sign_backup_key(account, number, time(signed_at)?)).map(SignedStatement::from)
    }

    /// Opens the index of a backup.
    #[wasm_bindgen(js_name = openBackup)]
    pub fn open_backup(
        &self,
        sealed: &[u8],
        device_key: &[u8],
        account: &[u8],
        now: f64,
    ) -> JsResult<Vec<u8>> {
        wrap(self.0.open_backup(sealed, device_key, account, time(now)?))
    }

    /// Seals the index of a backup to the key of another phrase.
    #[wasm_bindgen(js_name = resealBackup)]
    pub fn reseal_backup(
        &self,
        sealed: &[u8],
        device_key: &[u8],
        account: &[u8],
        now: f64,
        backup_key: &[u8],
    ) -> JsResult<Vec<u8>> {
        let now = time(now)?;
        wrap(
            self.0
                .reseal_backup(sealed, device_key, account, now, backup_key),
        )
    }

    /// The backup keys of the account, with the earlier ones that the hub keeps.
    #[wasm_bindgen(js_name = backupKeys)]
    pub fn backup_keys(&self, account: &[u8], earlier: Option<Vec<u8>>) -> JsResult<BackupKeys> {
        wrap(self.0.backup_keys(account, earlier)).map(BackupKeys)
    }
}

/// The backup keys that somebody with the root key has in hand.
#[wasm_bindgen]
pub struct BackupKeys(crate::BackupKeys);

#[wasm_bindgen]
impl BackupKeys {
    /// All of them, sealed for the next root key.
    #[wasm_bindgen(js_name = sealFor)]
    pub fn seal_for(&self, new_root_key: &RootKey) -> JsResult<Vec<u8>> {
        wrap(self.0.seal_for(&new_root_key.0))
    }

    /// Opens the index of a backup.
    pub fn open(&self, sealed: &[u8], device_key: &[u8], now: f64) -> JsResult<Vec<u8>> {
        wrap(self.0.open(sealed, device_key, time(now)?))
    }

    /// Seals the index of a backup to another key.
    pub fn reseal(
        &self,
        sealed: &[u8],
        device_key: &[u8],
        now: f64,
        backup_key: &[u8],
    ) -> JsResult<Vec<u8>> {
        wrap(self.0.reseal(sealed, device_key, time(now)?, backup_key))
    }
}

/// The root key or the voice key of an organisation.
#[wasm_bindgen]
pub struct OrganisationKey(crate::OrganisationKey);

#[wasm_bindgen]
impl OrganisationKey {
    /// A new root key for `organisation`.
    #[wasm_bindgen(js_name = generateRoot)]
    pub fn generate_root(organisation: &[u8]) -> JsResult<OrganisationKey> {
        wrap(crate::OrganisationKey::generate_root(organisation)).map(Self)
    }

    /// A new voice key for `organisation`.
    #[wasm_bindgen(js_name = generateVoice)]
    pub fn generate_voice(organisation: &[u8]) -> JsResult<OrganisationKey> {
        wrap(crate::OrganisationKey::generate_voice(organisation)).map(Self)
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

    /// The root key.
    #[wasm_bindgen(js_name = rootKey)]
    pub fn root_key(&self) -> JsResult<RootKey> {
        wrap(self.0.root_key()).map(RootKey)
    }

    /// A session of the organisation on the hub of `device`.
    pub fn session(&self, device: &Session) -> JsResult<Session> {
        wrap(self.0.session(&device.0)).map(Session)
    }

    /// The key as a share for the device itself.
    #[wasm_bindgen(js_name = shareWithSelf)]
    pub fn share_with_self(&self, device: &Session) -> JsResult<Vec<u8>> {
        wrap(self.0.share_with_self(&device.0))
    }

    /// The key as a share for one device of `account`.
    #[wasm_bindgen(js_name = shareWith)]
    pub fn share_with(
        &self,
        viewer: &ViewerState,
        account: &[u8],
        standing: &[u8],
        receiving_key: &[u8],
        system_time: f64,
    ) -> JsResult<Vec<u8>> {
        let now = time(system_time)?;
        wrap(
            self.0
                .share_with(&viewer.0, account, standing, receiving_key, now),
        )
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

    /// The receiving key envelope of the device.
    #[wasm_bindgen(js_name = receivingKey)]
    pub fn receiving_key(&self, issued_at: f64) -> JsResult<Vec<u8>> {
        wrap(self.0.receiving_key(time(issued_at)?))
    }

    /// Opens a share of a key of `organisation`.
    #[wasm_bindgen(js_name = openShare)]
    pub fn open_share(
        &self,
        organisation: &[u8],
        expected: &[u8],
        share: &[u8],
    ) -> JsResult<OrganisationKey> {
        wrap(self.0.open_share(organisation, expected, share)).map(OrganisationKey)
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
        draft: &StoryDraft,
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
        wrap(
            self.0
                .sign_image_story(&image, manifest, &draft.0, time(created_at)?),
        )
        .map(SignedStory)
    }

    /// Signs the media manifest of a video story. The draft holds the video
    /// alone.
    #[wasm_bindgen(js_name = signVideoStoryManifest)]
    pub fn sign_video_story_manifest(
        &self,
        draft: &PostDraft,
        provider: &[u8],
        created_at: f64,
    ) -> JsResult<SignedManifest> {
        let video = draft.one_video()?;
        wrap(
            self.0
                .sign_video_story_manifest(video, provider, time(created_at)?),
        )
        .map(SignedManifest)
    }

    /// Signs a video story that names the manifest. `content` holds the video
    /// alone.
    #[wasm_bindgen(js_name = signVideoStory)]
    pub fn sign_video_story(
        &self,
        content: &PostDraft,
        manifest: &[u8],
        draft: &StoryDraft,
        created_at: f64,
    ) -> JsResult<SignedStory> {
        wrap(
            self.0
                .sign_video_story(content.one_video()?, manifest, &draft.0, time(created_at)?),
        )
        .map(SignedStory)
    }

    /// Signs a text story.
    #[wasm_bindgen(js_name = signStory)]
    pub fn sign_story(
        &self,
        text: &str,
        draft: &StoryDraft,
        created_at: f64,
    ) -> JsResult<SignedStory> {
        wrap(self.0.sign_story(text, &draft.0, time(created_at)?)).map(SignedStory)
    }

    /// Signs the terms of a collaboration for a side, 1 or 2.
    #[wasm_bindgen(js_name = signTerms)]
    pub fn sign_terms(&self, terms: &[u8], side: u8, signed_at: f64) -> JsResult<Vec<u8>> {
        wrap(self.0.sign_terms(terms, side, time(signed_at)?))
    }

    /// Signs the index of a backup and seals it.
    #[wasm_bindgen(js_name = sealBackup)]
    pub fn seal_backup(&self, payload: &[u8], backup_key: &[u8]) -> JsResult<Vec<u8>> {
        wrap(self.0.seal_backup(payload, backup_key))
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

    /// Pins a root key from a root key statement and the root key changes
    /// served with it.
    #[wasm_bindgen(js_name = pinRootKey)]
    pub fn pin_root_key(
        &self,
        account: &[u8],
        envelope: &[u8],
        changes: Vec<Uint8Array>,
        system_time: f64,
    ) -> JsResult<f64> {
        let changes = changes.iter().map(Uint8Array::to_vec).collect();
        let now = time(system_time)?;
        number(wrap(self.0.pin_root_key(account, envelope, changes, now))?)
    }

    /// Pins the root key of an organisation that replaced a lost one, if it
    /// is `agreed`.
    #[wasm_bindgen(js_name = pinReplacedRootKey)]
    pub fn pin_replaced_root_key(
        &self,
        account: &[u8],
        envelope: &[u8],
        changes: Vec<Uint8Array>,
        agreed: &[u8],
        system_time: f64,
    ) -> JsResult<f64> {
        let changes = changes.iter().map(Uint8Array::to_vec).collect();
        let now = time(system_time)?;
        let pinned = self
            .0
            .pin_replaced_root_key(account, envelope, changes, agreed, now);
        number(wrap(pinned)?)
    }

    /// The root key that a root key statement names.
    #[wasm_bindgen(js_name = statedRootKey)]
    pub fn stated_root_key(
        &self,
        account: &[u8],
        envelope: &[u8],
        system_time: f64,
    ) -> JsResult<Vec<u8>> {
        wrap(
            self.0
                .stated_root_key(account, envelope, time(system_time)?),
        )
    }

    /// When the last replacement of a lost root key was signed, if any.
    #[wasm_bindgen(js_name = lostKeyReplacedAt)]
    pub fn lost_key_replaced_at(&self, account: &[u8]) -> JsResult<Option<f64>> {
        wrap(self.0.lost_key_replaced_at(account))?
            .map(number)
            .transpose()
    }

    /// Verifies a backup key statement.
    #[wasm_bindgen(js_name = backupKey)]
    pub fn backup_key(
        &self,
        account: &[u8],
        statement: &[u8],
        held: Option<Vec<u8>>,
        system_time: f64,
    ) -> JsResult<HeldBackupKey> {
        let now = time(system_time)?;
        wrap(self.0.backup_key(account, statement, held, now)).map(HeldBackupKey)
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

    /// The verified root key changes that lead to the pinned root key.
    #[wasm_bindgen(js_name = rootKeyChanges)]
    pub fn root_key_changes(&self, account: &[u8]) -> JsResult<Vec<Uint8Array>> {
        let changes = wrap(self.0.root_key_changes(account))?;
        Ok(changes.iter().map(|c| c.as_slice().into()).collect())
    }

    /// When the change that replaced the root key was signed, if one did.
    #[wasm_bindgen(js_name = rootKeyReplacedAt)]
    pub fn root_key_replaced_at(&self, account: &[u8], root_key: &[u8]) -> JsResult<Option<f64>> {
        let at = self.0.root_key_replaced_at(account, root_key);
        wrap(at)?.map(number).transpose()
    }

    /// When each root key change that lists the device key was signed.
    #[wasm_bindgen(js_name = rootKeyChangesNaming)]
    pub fn root_key_changes_naming(
        &self,
        account: &[u8],
        device_key_id: &[u8],
        ended: bool,
    ) -> JsResult<Vec<f64>> {
        let changes = self
            .0
            .root_key_changes_naming(account, device_key_id, ended);
        wrap(changes)?.into_iter().map(number).collect()
    }

    /// When the hub recorded the device key, if the key standing answer says
    /// that it acts for the account.
    #[wasm_bindgen(js_name = verifyStanding)]
    pub fn verify_standing(
        &self,
        account: &[u8],
        device_key_id: &[u8],
        envelope: &[u8],
        system_time: f64,
    ) -> JsResult<Option<f64>> {
        let now = time(system_time)?;
        let at = self
            .0
            .verify_standing(account, device_key_id, envelope, now);
        wrap(at)?.map(number).transpose()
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
        VerifiedPost::new(wrap(self.0.verify_post(
            record,
            post,
            manifest,
            standings,
            requested_post,
            requested_account,
            time(system_time)?,
        ))?)
    }

    /// Verifies the draft of a part of a collaboration.
    #[wasm_bindgen(js_name = verifyDraft)]
    #[expect(clippy::too_many_arguments, reason = "the inputs of the check")]
    pub fn verify_draft(
        &self,
        post: &[u8],
        manifest: Option<Vec<u8>>,
        manifest_received_at: Option<f64>,
        standings: Vec<Uint8Array>,
        requested_post: &[u8],
        account: &[u8],
        received_at: f64,
        system_time: f64,
    ) -> JsResult<VerifiedPost> {
        let standings = standings.iter().map(Uint8Array::to_vec).collect();
        VerifiedPost::new(wrap(self.0.verify_draft(
            post,
            manifest,
            manifest_received_at.map(time).transpose()?,
            standings,
            requested_post,
            account,
            time(received_at)?,
            time(system_time)?,
        ))?)
    }

    /// Verifies the draft of a part that is a story.
    #[wasm_bindgen(js_name = verifyStoryDraft)]
    #[expect(clippy::too_many_arguments, reason = "the inputs of the check")]
    pub fn verify_story_draft(
        &self,
        story: &[u8],
        manifest: Option<Vec<u8>>,
        manifest_received_at: Option<f64>,
        standings: Vec<Uint8Array>,
        requested_story: &[u8],
        account: &[u8],
        mention: Option<Vec<u8>>,
        received_at: f64,
        system_time: f64,
    ) -> JsResult<VerifiedStory> {
        let standings = standings.iter().map(Uint8Array::to_vec).collect();
        VerifiedStory::new(wrap(self.0.verify_story_draft(
            story,
            manifest,
            manifest_received_at.map(time).transpose()?,
            standings,
            requested_story,
            account,
            mention,
            time(received_at)?,
            time(system_time)?,
        ))?)
    }

    /// Verifies the derivation of a video or a recording of a draft.
    #[wasm_bindgen(js_name = verifyDraftDerivation)]
    #[expect(clippy::too_many_arguments, reason = "the inputs of the check")]
    pub fn verify_draft_derivation(
        &self,
        draft: &[u8],
        is_story: bool,
        manifest: &[u8],
        manifest_received_at: f64,
        standings: Vec<Uint8Array>,
        requested: &[u8],
        account: &[u8],
        received_at: f64,
        original: &[u8],
        derivation: &[u8],
        system_time: f64,
    ) -> JsResult<Vec<DerivedObject>> {
        let standings = standings.iter().map(Uint8Array::to_vec).collect();
        let objects = wrap(self.0.verify_draft_derivation(
            draft,
            is_story,
            manifest,
            time(manifest_received_at)?,
            standings,
            requested,
            account,
            time(received_at)?,
            original,
            derivation,
            time(system_time)?,
        ))?;
        Ok(objects.into_iter().map(DerivedObject).collect())
    }

    /// Verifies the derivation of a video or a recording of a draft that the
    /// members of an organisation share.
    #[wasm_bindgen(js_name = verifySharedDerivation)]
    #[expect(clippy::too_many_arguments, reason = "the inputs of the check")]
    pub fn verify_shared_derivation(
        &self,
        manifest: &[u8],
        manifest_received_at: f64,
        standings: Vec<Uint8Array>,
        account: &[u8],
        original: &[u8],
        is_sound: bool,
        derivation: &[u8],
        system_time: f64,
    ) -> JsResult<Vec<DerivedObject>> {
        let standings = standings.iter().map(Uint8Array::to_vec).collect();
        let objects = wrap(self.0.verify_shared_derivation(
            manifest,
            time(manifest_received_at)?,
            standings,
            account,
            original,
            is_sound,
            derivation,
            time(system_time)?,
        ))?;
        Ok(objects.into_iter().map(DerivedObject).collect())
    }

    /// Verifies the derivation of a video or a recording of a post.
    #[wasm_bindgen(js_name = verifyDerivation)]
    #[expect(
        clippy::too_many_arguments,
        reason = "the inputs of posts section 11 and of storage section 9.2"
    )]
    pub fn verify_derivation(
        &self,
        record: &[u8],
        post: &[u8],
        manifest: &[u8],
        standings: Vec<Uint8Array>,
        requested_post: &[u8],
        original: &[u8],
        derivation: &[u8],
        system_time: f64,
    ) -> JsResult<Vec<DerivedObject>> {
        let standings = standings.iter().map(Uint8Array::to_vec).collect();
        let objects = wrap(self.0.verify_derivation(
            record,
            post,
            manifest,
            standings,
            requested_post,
            original,
            derivation,
            time(system_time)?,
        ))?;
        Ok(objects.into_iter().map(DerivedObject).collect())
    }

    /// Verifies the derivations of the images of a post.
    #[wasm_bindgen(js_name = verifyImageVersions)]
    #[expect(
        clippy::too_many_arguments,
        reason = "the inputs of posts section 11 and of storage section 9.2"
    )]
    pub fn verify_image_versions(
        &self,
        record: &[u8],
        post: &[u8],
        manifest: &[u8],
        standings: Vec<Uint8Array>,
        requested_post: &[u8],
        derivations: Vec<Uint8Array>,
        system_time: f64,
    ) -> JsResult<Vec<ImageVersion>> {
        let versions = wrap(self.0.verify_image_versions(
            record,
            post,
            manifest,
            standings.iter().map(Uint8Array::to_vec).collect(),
            requested_post,
            derivations.iter().map(Uint8Array::to_vec).collect(),
            time(system_time)?,
        ))?;
        Ok(versions.into_iter().map(ImageVersion).collect())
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

    /// Verifies a comment of the viewer's own account.
    #[wasm_bindgen(js_name = verifyOwnComment)]
    pub fn verify_own_comment(
        &self,
        comment: &[u8],
        standings: Vec<Uint8Array>,
        account: &[u8],
        received_at: f64,
        system_time: f64,
    ) -> JsResult<VerifiedComment> {
        let standings = standings.iter().map(Uint8Array::to_vec).collect();
        VerifiedComment::new(wrap(self.0.verify_own_comment(
            comment,
            standings,
            account,
            time(received_at)?,
            time(system_time)?,
        ))?)
    }

    /// Verifies a side's signature under the terms of a collaboration.
    #[wasm_bindgen(js_name = verifyTerms)]
    #[expect(clippy::too_many_arguments, reason = "the inputs of the check")]
    pub fn verify_terms(
        &self,
        signature: &[u8],
        standings: Vec<Uint8Array>,
        account: &[u8],
        terms: &[u8],
        side: u8,
        received_at: f64,
        system_time: f64,
    ) -> JsResult<VerifiedTermsSignature> {
        let standings = standings.iter().map(Uint8Array::to_vec).collect();
        VerifiedTermsSignature::new(wrap(self.0.verify_terms(
            signature,
            standings,
            account,
            terms,
            side,
            time(received_at)?,
            time(system_time)?,
        ))?)
    }

    /// Verifies the likes and views of a part of a collaboration.
    #[wasm_bindgen(js_name = verifyFigures)]
    pub fn verify_figures(
        &self,
        record: &[u8],
        draft: &[u8],
        account: &[u8],
        system_time: f64,
    ) -> JsResult<VerifiedFigures> {
        VerifiedFigures::new(wrap(self.0.verify_figures(
            record,
            draft,
            account,
            time(system_time)?,
        ))?)
    }

    /// Verifies one story of an account's list.
    #[expect(
        clippy::too_many_arguments,
        reason = "the inputs of stories section 9, one by one"
    )]
    #[wasm_bindgen(js_name = verifyStory)]
    pub fn verify_story(
        &self,
        record: &[u8],
        story: &[u8],
        manifest: Option<Vec<u8>>,
        standings: Vec<Uint8Array>,
        requested_account: &[u8],
        mention: Option<Vec<u8>>,
        system_time: f64,
    ) -> JsResult<VerifiedStory> {
        let standings = standings.iter().map(Uint8Array::to_vec).collect();
        VerifiedStory::new(wrap(self.0.verify_story(
            record,
            story,
            manifest,
            standings,
            requested_account,
            mention,
            time(system_time)?,
        ))?)
    }

    /// Verifies the story a moderation case names, also after its end.
    #[expect(
        clippy::too_many_arguments,
        reason = "the inputs of stories section 9, one by one"
    )]
    #[wasm_bindgen(js_name = verifyStoryForCase)]
    pub fn verify_story_for_case(
        &self,
        record: &[u8],
        story: &[u8],
        manifest: Option<Vec<u8>>,
        standings: Vec<Uint8Array>,
        requested_story: &[u8],
        requested_account: &[u8],
        mention: Option<Vec<u8>>,
        system_time: f64,
    ) -> JsResult<VerifiedStory> {
        let standings = standings.iter().map(Uint8Array::to_vec).collect();
        VerifiedStory::new(wrap(self.0.verify_story_for_case(
            record,
            story,
            manifest,
            standings,
            requested_story,
            requested_account,
            mention,
            time(system_time)?,
        ))?)
    }

    /// Verifies the derivation of the video of a story, for a moderator's
    /// case also after the story's end.
    #[wasm_bindgen(js_name = verifyStoryDerivation)]
    #[expect(
        clippy::too_many_arguments,
        reason = "the inputs of stories section 9 and of storage section 9.2"
    )]
    pub fn verify_story_derivation(
        &self,
        record: &[u8],
        story: &[u8],
        manifest: &[u8],
        standings: Vec<Uint8Array>,
        requested_story: &[u8],
        requested_account: &[u8],
        derivation: &[u8],
        system_time: f64,
        for_case: bool,
    ) -> JsResult<Vec<DerivedObject>> {
        let standings = standings.iter().map(Uint8Array::to_vec).collect();
        let objects = wrap(self.0.verify_story_derivation(
            record,
            story,
            manifest,
            standings,
            requested_story,
            requested_account,
            derivation,
            time(system_time)?,
            for_case,
        ))?;
        Ok(objects.into_iter().map(DerivedObject).collect())
    }
}
