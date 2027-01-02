//! Step 3 of the publish gate of section 8 of `docs/protocol/storage.md`:
//! the scan of every object a manifest lists.
//!
//! What a scan is. The hub scans an object by its media type, whatever its
//! role: section 8 makes no exception for previews, renditions or roles it
//! does not know. An entry of type JPEG, PNG or WebP, or AVIF on a hub with a
//! process that decodes it, is fetched from the
//! hosted provider, verified against its content id and size, and inspected
//! with `ws-imaging` as the type the entry declares, which is the type a
//! viewer decodes it as (section 7.1). A video or a file of sound has a scan
//! of its own, `crate::video`. Every other type, HEIC included, is refused with
//! `media_type_not_supported` before anything is fetched.
//!
//! The verdict. A scan's verdict depends only on the bytes, the declared
//! type and the scanner with its limits, so the store keeps it under those
//! four, in `media.scanned_objects`, and names no account and no manifest.
//! The hub first asks the provider whether it serves each object and at
//! which size, and looks up a verdict only for an object it serves at the
//! entry's size. So a kept verdict is answered only about bytes that
//! anyone who knows the content id can fetch at that moment and scan
//! themselves, and links no two accounts. About an object that is gone,
//! the hub answers `objects_missing`, as for an id nobody uploaded. A
//! scanner whose [`Scanner::version`] differs finds no verdict and scans
//! again.
//!
//! What a scan yields besides the verdict. The scan runs `ws-imaging`'s
//! `derive`, which checks the image as `inspect` does in the same decode
//! and derives the display hints of posts section 10.4 from it: the size
//! as shown, the blurhash, the dominant colour and the luminance. The
//! store keeps them with an accepted verdict, under the same four, for the
//! posts module, which checks the aspect ratio of each image block against
//! the size and serves the hints with the post. The preview is kept only for an
//! image on a storage node, see `store::publish`. The fingerprints go to the
//! list of known pictures of a hub that has one, see `crate::known`.
//!
//! Where the work runs. A registration scans its objects one after the
//! other. For an object without a kept verdict it waits, inside the
//! request, for the turn of its account from the [`ScanGate`], of which
//! each account has one. With the turn it starts a task of its own that
//! waits for one of the hub's scan slots, fetches the object, scans it on
//! a blocking thread (`tokio::task::spawn_blocking`), never on a thread of
//! the async runtime, and keeps the verdict. The task goes on when the
//! request ends, so the place in line belongs to the account: one account
//! has at most one scan task however many registrations it sends, and the
//! slots go to the waiting accounts in turn, because each account has at
//! most one task waiting for a slot. The bounds hold per process. An object on
//! a storage node is fetched before the hub waits for a slot, so that a slow
//! node holds none.

use std::collections::HashMap;
use std::fmt;
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::{OwnedMutexGuard, OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;
use tracing::warn;
use ws_imaging::{
    DeriveError, DisplayHints, ImageType, Limits as ImageLimits, MediaProcessor, Picture, Preview,
    Refusal, RustProcessor,
};
use ws_protocol::{AccountId, MediaType};

use crate::avif::AvifDecoder;
use crate::error::{Code, Failure};

/// How many scans the hub runs at once, in each process. One scan of an
/// image at the default limits of `ws-imaging` holds up to its decoded
/// bytes estimate, 512 MiB, and the input, 64 MiB, so two slots bound the
/// memory of scanning at about 1.2 GiB. A 12-megapixel photo takes about
/// 0.3 seconds (crates/ws-imaging/README.md, "Time"), so two slots scan
/// about six photos a second.
pub const SCAN_SLOTS: usize = 2;

/// Raise this when a change to `ws-imaging` changes a verdict for any
/// input, so that verdicts kept by the earlier version are not reused.
/// [`ImageScanner::version`] carries it together with the limits.
///
/// Revision 2 refuses every animation, also one of a single frame.
/// Revision 3 keeps the display hints with every accepted verdict.
pub const SCANNER_REVISION: u32 = 3;

/// What a scan derives from an image it accepts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// The display hints.
    pub hints: DisplayHints,
    /// The preview.
    pub preview: Preview,
    /// What a list of known pictures is asked with, see
    /// [`ws_imaging::Derived::fingerprints`].
    pub fingerprints: Vec<[u8; 32]>,
}

/// Scans the bytes of one object. The module runs it on a blocking thread.
pub trait Scanner: Send + Sync + 'static {
    /// Names the scanner and every setting that changes its verdicts. The
    /// store keeps verdicts under it and reuses only those of the same
    /// version.
    fn version(&self) -> &str;

    /// The largest input the scanner reads. The hub refuses a larger
    /// object without fetching it, and never reads more than this many
    /// bytes of an object.
    fn max_input_bytes(&self) -> u64;

    /// Scans `bytes`, declared as `declared`, and derives what an image it
    /// accepts shows. Synchronous and CPU-bound.
    ///
    /// # Errors
    ///
    /// [`DeriveError::Refused`] with the scanner's [`Refusal`], or another
    /// [`DeriveError`] for a defect of the scanner, of which the hub keeps
    /// no verdict.
    fn scan(&self, bytes: &[u8], declared: ImageType) -> Result<Shown, DeriveError>;

    /// Whether it can scan an AVIF.
    fn scans_avif(&self) -> bool {
        false
    }

    /// A JPEG or an AVIF this scanner accepted, in the sizes of its smaller
    /// versions, the largest first, see [`MediaProcessor::renditions`]. Synchronous and
    /// CPU-bound. A scanner that does not scale makes none.
    ///
    /// # Errors
    ///
    /// [`DeriveError`] for a defect of the scanner.
    fn renditions(&self, _photo: &[u8], _: ImageType) -> Result<Vec<Picture>, DeriveError> {
        Ok(Vec::new())
    }
}

/// The [`Scanner`] of the hub: [`RustProcessor::derive`] with the default
/// limits of `ws-imaging`, which refuse animation, location and personal
/// metadata among others (see its README). It refuses what
/// [`RustProcessor::inspect`] refuses, in the same decode.
pub struct ImageScanner {
    processor: RustProcessor,
    version: String,
    scans_avif: bool,
}

impl ImageScanner {
    /// The scanner with the default limits of `ws-imaging`.
    pub fn new() -> Self {
        let limits = ImageLimits::DEFAULT;
        Self {
            processor: RustProcessor::new(limits),
            version: version_of(&limits),
            scans_avif: false,
        }
    }

    /// The same scanner, which has `decoder` decode an AVIF. It gives the same
    /// verdict on every other image, so its version stays.
    #[must_use]
    pub fn with_avif_decoder(mut self, decoder: AvifDecoder) -> Self {
        self.processor = self.processor.with_av1(Arc::new(decoder));
        self.scans_avif = true;
        self
    }
}

/// The version of a scanner with `limits`: the revision and every field
/// of the limits, by their `Debug` text.
fn version_of(limits: &ImageLimits) -> String {
    format!("ws-imaging r{SCANNER_REVISION} {limits:?}")
}

impl Default for ImageScanner {
    fn default() -> Self {
        Self::new()
    }
}

impl Scanner for ImageScanner {
    fn version(&self) -> &str {
        &self.version
    }

    fn max_input_bytes(&self) -> u64 {
        u64::try_from(self.processor.limits().max_input_bytes).unwrap_or(u64::MAX)
    }

    fn scan(&self, bytes: &[u8], declared: ImageType) -> Result<Shown, DeriveError> {
        let derived = self.processor.derive(bytes, declared)?;
        Ok(Shown {
            hints: derived.hints,
            preview: derived.preview,
            fingerprints: derived.fingerprints,
        })
    }

    fn scans_avif(&self) -> bool {
        self.scans_avif
    }

    fn renditions(&self, photo: &[u8], declared: ImageType) -> Result<Vec<Picture>, DeriveError> {
        self.processor.renditions(photo, declared)
    }
}

impl fmt::Debug for dyn Scanner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Scanner")
            .field("version", &self.version())
            .finish()
    }
}

/// Whether a hub that is set up in full scans originals of `media_type`, and so
/// accepts them in a manifest. AVIF takes a process that decodes it, without
/// which [`scanned_type`] has no answer. The client core keeps the same list
/// (`ws_ffi::HUB_IMAGE_TYPES`) to refuse other types before an upload; a
/// test in `ws-api` holds the two together.
pub const fn scans(media_type: MediaType) -> bool {
    matches!(
        media_type,
        MediaType::Jpeg | MediaType::Png | MediaType::Webp | MediaType::Avif
    )
}

/// The image type `scanner` scans an entry of `media_type` as, or `None`
/// for a type it does not scan.
pub(crate) fn scanned_type(media_type: MediaType, scanner: &dyn Scanner) -> Option<ImageType> {
    match media_type {
        MediaType::Jpeg => Some(ImageType::Jpeg),
        MediaType::Png => Some(ImageType::Png),
        MediaType::Webp => Some(ImageType::Webp),
        MediaType::Avif => scanner.scans_avif().then_some(ImageType::Avif),
        MediaType::Heic
        | MediaType::Mp4
        | MediaType::QuickTime
        | MediaType::Mp2t
        | MediaType::HlsPlaylist
        | MediaType::AudioMp4
        | MediaType::Sealed
        | MediaType::Unknown(_) => None,
    }
}

/// What a scan decided about one object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// The object passed.
    Accepted,
    /// The object is refused with this code, one of [`Code::IMAGE`].
    Refused(Code),
}

impl Verdict {
    /// The verdict for a scanner's answer, or `Err` with the scanner's
    /// detail when the answer is no verdict on the object:
    /// [`Refusal::Defect`], and a failure of `derive` that is no refusal,
    /// are defects of the scanner. The caller answers an internal error
    /// and keeps nothing, as for a panic. [`Refusal::NotDecoded`] is none
    /// either, and the caller answers it before it asks here.
    pub(crate) fn of<T>(answer: &Result<T, DeriveError>) -> Result<Self, String> {
        match answer {
            Ok(_) => Ok(Self::Accepted),
            Err(DeriveError::Refused(Refusal::Defect(detail))) => Err((*detail).to_owned()),
            Err(DeriveError::Refused(refusal @ Refusal::NotDecoded)) => Err(refusal.to_string()),
            Err(DeriveError::Refused(refusal)) => Ok(Self::Refused(refusal_code(refusal))),
            Err(failure) => Err(failure.to_string()),
        }
    }

    /// The verdict as the store keeps it.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Refused(code) => code.as_str(),
        }
    }

    /// A verdict the store kept, or `None` for text it never writes.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        if text == "accepted" {
            return Some(Self::Accepted);
        }
        Code::IMAGE
            .into_iter()
            .find(|code| code.as_str() == text)
            .map(Self::Refused)
    }
}

/// The detail of a refusal with `code` about an object a manifest lists: what
/// the composer fixes. It names no byte of the file.
pub(crate) const fn detail(code: Code) -> &'static str {
    match code {
        Code::MediaTypeNotSupported => {
            "The hub accepts only JPEG, PNG and WebP images, MP4 videos and files of sound, and \
             AVIF images if its operator set that up."
        }
        Code::ImageTypeMismatch => {
            "These objects are not images of the media type their entries declare."
        }
        Code::ImageOverLimit => {
            "These images are above the hub's limits: still images only, no animation, and at \
             most 64 MiB, 16384 pixels on a side, 2^26 pixels, 64 KiB of metadata and 512 MiB \
             of decoding memory, which large lossless WebP images can pass. An AVIF has at most \
             2160 pixels on a side."
        }
        Code::ImageTruncated => "These images end before their data does. Upload them whole.",
        Code::ImageTrailingData => "Bytes follow the end of these images. Remove them.",
        Code::ImageMalformed => {
            "These images do not decode, or are of a kind the hub refuses, \
             such as a progressive JPEG or an AVIF with more in it than one picture. Encode them \
             again as baseline JPEG, PNG or WebP."
        }
        Code::ImageUnsupportedOrientation => {
            "These PNG or WebP images carry an EXIF orientation. Apply it to the pixels \
             and write orientation 1 or none."
        }
        Code::ImageLocationMetadata => "These images carry GPS data. Remove it.",
        Code::ImagePersonalMetadata => {
            "These images carry metadata that can identify a person or a device, \
             or that the hub does not read. Remove it."
        }
        Code::ScanPending => {
            "The hub has not finished these files. Wait and ask again; upload nothing again."
        }
        Code::ScanFailed => {
            "The hub could not check these files. Send this once more, and a photo as JPEG."
        }
        Code::VideoTooLong => {
            "These files are too long: a video for a post has at most 10 minutes, one for a \
             story 60 seconds."
        }
        Code::VideoTooLarge => "These files are larger than 1 GiB.",
        Code::VideoQualityTooHigh => {
            "These videos are above 1920 by 1080 pixels or 25 Mbit/s. Export them smaller."
        }
        Code::VideoUnsupportedFormat => {
            "These files are in a format the hub does not take. Export them as MP4 with H.264 \
             in standard dynamic range and AAC sound."
        }
        Code::VideoTypeMismatch => {
            "These files have no picture, or no sound, as their media type says they do."
        }
        Code::VideoMalformed => "These files are damaged or not whole. Export them again.",
        Code::VideoNotCleanCopy => {
            "These files hold data that the clean copy leaves out, such as a place or a name. \
             Write the clean copy and upload that."
        }
        _ => "The hub refused these objects.",
    }
}

/// The problem code for each code of [`Refusal::code`], as the README's
/// table of refusals names it: the scanner's code with `image_` in front.
/// `unsupported_type` maps to `image_malformed`: `ws-imaging` answers it
/// only for HEIC and for AVIF without a decoder, which the hub refuses before
/// the scan, so no input reaches it. `not_decoded` and `defect` are no verdicts.
const REFUSAL_CODES: [(&str, Code); 9] = [
    ("type_mismatch", Code::ImageTypeMismatch),
    ("unsupported_type", Code::ImageMalformed),
    ("over_limit", Code::ImageOverLimit),
    ("truncated", Code::ImageTruncated),
    ("trailing_data", Code::ImageTrailingData),
    ("malformed", Code::ImageMalformed),
    ("unsupported_orientation", Code::ImageUnsupportedOrientation),
    ("location_metadata", Code::ImageLocationMetadata),
    ("personal_metadata", Code::ImagePersonalMetadata),
];

/// The problem code for a refusal of the scanner that is a verdict, which
/// is every one but [`Refusal::Defect`] and [`Refusal::NotDecoded`], see
/// [`Verdict::of`]. `Refusal`
/// may gain variants: the hub refuses an image for a code it does not
/// know as malformed, never accepts it, and a test of the codes
/// `ws-imaging` documents fails until the new code has its row.
fn refusal_code(refusal: &Refusal) -> Code {
    code_for(refusal.code())
}

fn code_for(refusal: &str) -> Code {
    REFUSAL_CODES
        .iter()
        .find(|(known, _)| *known == refusal)
        .map_or(Code::ImageMalformed, |(_, code)| *code)
}

/// The scan slots of the hub and the turn of each account, see the module
/// docs.
pub(crate) struct ScanGate {
    slots: Arc<Semaphore>,
    accounts: Mutex<HashMap<AccountId, Arc<tokio::sync::Mutex<()>>>>,
    /// Account turns asked for and not granted yet.
    waiting_for_turn: AtomicUsize,
    /// Slots asked for and not granted yet.
    waiting_for_slot: AtomicUsize,
    /// Scan tasks that run, each holding the turn of its account.
    tasks: AtomicUsize,
    /// When the gate last logged a long wait for a slot.
    long_wait_logged: Mutex<Option<Instant>>,
}

impl fmt::Debug for ScanGate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScanGate")
            .field("free_slots", &self.slots.available_permits())
            .field(
                "waiting_for_turn",
                &self.waiting_for_turn.load(Ordering::SeqCst),
            )
            .field(
                "waiting_for_slot",
                &self.waiting_for_slot.load(Ordering::SeqCst),
            )
            .field("tasks", &self.tasks.load(Ordering::SeqCst))
            .finish()
    }
}

/// The turn of one account: whoever holds it may ask for a slot. On drop
/// it removes the account's entry once nobody else holds or waits for it,
/// so the map holds only accounts that scan or wait.
pub(crate) struct AccountTurn {
    gate: Arc<ScanGate>,
    account: AccountId,
    lock: Option<Arc<tokio::sync::Mutex<()>>>,
    guard: Option<OwnedMutexGuard<()>>,
}

impl Drop for AccountTurn {
    fn drop(&mut self) {
        drop(self.guard.take());
        drop(self.lock.take());
        let mut accounts = self
            .gate
            .accounts
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // Every clone of an entry is made under this map lock, so a count
        // of 1 means only the map holds it and nobody can take it now.
        if accounts
            .get(&self.account)
            .is_some_and(|lock| Arc::strong_count(lock) == 1)
        {
            accounts.remove(&self.account);
        }
    }
}

/// Counts while it lives: a wait that is not granted yet, or a scan task.
struct Counted<'a>(&'a AtomicUsize);

impl<'a> Counted<'a> {
    fn new(counter: &'a AtomicUsize) -> Self {
        counter.fetch_add(1, Ordering::SeqCst);
        Self(counter)
    }
}

impl Drop for Counted<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A scan task, counted while it lives.
pub(crate) struct ScanTask {
    gate: Arc<ScanGate>,
}

impl Drop for ScanTask {
    fn drop(&mut self) {
        self.gate.tasks.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A slot that waits this long before it is granted is logged: the line
/// at the slots is long, and registrations end at the request timeout
/// and retry.
const LONG_WAIT: Duration = Duration::from_secs(10);

/// The gate logs a long wait at most once in this time, however many
/// scans wait, so the accounts in line cannot fill the log with it.
const LONG_WAIT_LOG_EVERY: Duration = Duration::from_secs(60);

/// Whether a long wait is logged at `now`, given when one was last logged.
fn logs_long_wait(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|last| now.saturating_duration_since(last) >= LONG_WAIT_LOG_EVERY)
}

impl ScanGate {
    /// A gate with `slots` scan slots.
    pub(crate) fn new(slots: NonZeroUsize) -> Arc<Self> {
        Arc::new(Self {
            slots: Arc::new(Semaphore::new(slots.get())),
            accounts: Mutex::new(HashMap::new()),
            waiting_for_turn: AtomicUsize::new(0),
            waiting_for_slot: AtomicUsize::new(0),
            tasks: AtomicUsize::new(0),
            long_wait_logged: Mutex::new(None),
        })
    }

    /// Waits for the turn of `account`. A future dropped while it waits
    /// gives up its place.
    pub(crate) async fn account_turn(self: &Arc<Self>, account: AccountId) -> AccountTurn {
        let _waiting = Counted::new(&self.waiting_for_turn);
        let lock = Arc::clone(
            self.accounts
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(account)
                .or_default(),
        );
        let mut turn = AccountTurn {
            gate: Arc::clone(self),
            account,
            lock: Some(Arc::clone(&lock)),
            guard: None,
        };
        turn.guard = Some(lock.lock_owned().await);
        turn
    }

    /// Counts a scan task until the result is dropped.
    pub(crate) fn task(self: &Arc<Self>) -> ScanTask {
        self.tasks.fetch_add(1, Ordering::SeqCst);
        ScanTask {
            gate: Arc::clone(self),
        }
    }

    /// Waits for a slot, in the order of asking. Only the holder of an
    /// account's turn asks, so each account waits here at most once.
    pub(crate) async fn slot(&self) -> Result<OwnedSemaphorePermit, Failure> {
        let waiting = Counted::new(&self.waiting_for_slot);
        let asked = Instant::now();
        let slot = Arc::clone(&self.slots)
            .acquire_owned()
            .await
            .map_err(|_| Failure::Internal("the scan slots were closed"))?;
        drop(waiting);
        let waited = asked.elapsed();
        if waited >= LONG_WAIT {
            let now = Instant::now();
            let mut logged = self
                .long_wait_logged
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if logs_long_wait(*logged, now) {
                *logged = Some(now);
                warn!(
                    waited_secs = waited.as_secs(),
                    waiting = self.waiting_for_slot.load(Ordering::SeqCst),
                    "media: a scan waited long for a slot"
                );
            }
        }
        Ok(slot)
    }

    /// Account turns asked for and not granted yet.
    #[cfg(test)]
    pub(crate) fn waiting_for_turn(&self) -> usize {
        self.waiting_for_turn.load(Ordering::SeqCst)
    }

    /// Slots asked for and not granted yet.
    #[cfg(test)]
    pub(crate) fn waiting_for_slot(&self) -> usize {
        self.waiting_for_slot.load(Ordering::SeqCst)
    }

    /// Scan tasks that run.
    #[cfg(test)]
    pub(crate) fn tasks(&self) -> usize {
        self.tasks.load(Ordering::SeqCst)
    }

    /// Slots no scan holds.
    #[cfg(test)]
    pub(crate) fn free_slots(&self) -> usize {
        self.slots.available_permits()
    }

    /// Accounts that hold or wait for a turn.
    #[cfg(test)]
    pub(crate) fn accounts(&self) -> usize {
        self.accounts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_wait_is_logged_once_in_a_minute() {
        let first = Instant::now();
        assert!(logs_long_wait(None, first));
        assert!(!logs_long_wait(Some(first), first));
        assert!(!logs_long_wait(
            Some(first),
            first + Duration::from_secs(59)
        ));
        assert!(logs_long_wait(Some(first), first + LONG_WAIT_LOG_EVERY));
    }

    #[test]
    fn verdicts_keep_their_text() {
        for verdict in
            std::iter::once(Verdict::Accepted).chain(Code::IMAGE.into_iter().map(Verdict::Refused))
        {
            assert_eq!(Verdict::parse(verdict.as_str()), Some(verdict));
        }
        assert_eq!(Verdict::parse("over_limit"), None);
        assert_eq!(Verdict::parse(""), None);
    }

    /// The codes in the first column of the table under `heading` in
    /// `markdown`.
    fn table_codes(markdown: &str, heading: &str) -> Vec<String> {
        let section = markdown
            .split(heading)
            .nth(1)
            .unwrap_or_else(|| panic!("no section {heading}"));
        section
            .lines()
            .skip_while(|line| !line.starts_with('|'))
            .take_while(|line| line.starts_with('|'))
            .filter_map(|line| {
                let cell = line.split('|').nth(1)?.trim();
                Some(cell.strip_prefix('`')?.strip_suffix('`')?.to_owned())
            })
            .collect()
    }

    /// Every refusal `ws-imaging` gives, by the codes its README lists and
    /// the codes its `Refusal::code` returns, has the code the media
    /// README's table names: a new refusal fails here until it has a row
    /// in `REFUSAL_CODES`.
    #[test]
    fn every_refusal_of_the_scanner_has_its_code() {
        let mut documented =
            table_codes(include_str!("../../../ws-imaging/README.md"), "## Refusals");
        let source = include_str!("../../../ws-imaging/src/error.rs");
        let code_fn = source
            .split("pub const fn code(&self)")
            .nth(1)
            .and_then(|rest| rest.split("\n    }\n").next())
            .unwrap_or_else(|| panic!("no Refusal::code in ws-imaging"));
        let mut returned: Vec<String> = code_fn
            .lines()
            .filter_map(|line| Some(line.split("=> \"").nth(1)?.split('"').next()?.to_owned()))
            .collect();
        documented.sort();
        returned.sort();
        assert_eq!(documented, returned, "ws-imaging's README and code differ");
        // These are no verdicts and have no problem code of their own.
        documented.retain(|code| code != "defect" && code != "not_decoded");
        assert_eq!(documented.len() + 2, returned.len());
        assert_eq!(
            Verdict::of::<()>(&Err(DeriveError::Refused(Refusal::Defect("a detail")))),
            Err("a detail".to_owned())
        );
        let mut mapped: Vec<String> = REFUSAL_CODES
            .iter()
            .map(|(code, _)| (*code).to_owned())
            .collect();
        mapped.sort();
        assert_eq!(mapped, documented, "REFUSAL_CODES and ws-imaging differ");

        let named = table_codes(include_str!("../README.md"), "A refusal of the scanner");
        for refusal in &documented {
            let code = code_for(refusal);
            if refusal == "unsupported_type" {
                assert_eq!(code, Code::ImageMalformed);
                continue;
            }
            assert_eq!(code.as_str(), format!("image_{refusal}"));
            assert!(named.iter().any(|name| name == code.as_str()), "{code:?}");
        }
        // Every code the scan can give is a verdict the store keeps, and
        // every such verdict comes from a refusal.
        let given: Vec<Code> = documented.iter().map(|refusal| code_for(refusal)).collect();
        for code in Code::IMAGE {
            assert!(given.contains(&code), "{code:?} comes from no refusal");
        }
        for code in given {
            assert!(Code::IMAGE.contains(&code), "{code:?} is no verdict");
        }
    }

    #[test]
    fn only_jpeg_png_and_webp_are_scanned_and_avif_with_a_decoder() {
        let plain = ImageScanner::new();
        let decoding = ImageScanner::new().with_avif_decoder(AvifDecoder::new("/nowhere".into()));
        for code in 1..=u16::MAX {
            let Ok(media_type) = MediaType::from_code(code) else {
                continue;
            };
            let expected = match code {
                1 => Some(ImageType::Jpeg),
                2 => Some(ImageType::Png),
                3 => Some(ImageType::Webp),
                _ => None,
            };
            assert_eq!(scanned_type(media_type, &plain), expected, "{code}");
            let expected = expected.or((code == 4).then_some(ImageType::Avif));
            assert_eq!(scanned_type(media_type, &decoding), expected, "{code}");
            assert_eq!(scans(media_type), expected.is_some(), "{code}");
        }
    }

    /// The numbers of `limits` as the detail of `image_over_limit` and
    /// the README write them: the input, the side, the pixels, the
    /// metadata and the decoding memory. Each must be a whole number of
    /// the unit it is written in, and the texts say "still images only".
    fn stated_limits(limits: &ImageLimits) -> [String; 5] {
        assert_eq!(limits.max_input_bytes % (1 << 20), 0);
        assert_eq!(limits.max_decoded_bytes % (1 << 20), 0);
        assert_eq!(limits.max_metadata_bytes % (1 << 10), 0);
        assert_eq!(limits.max_width, limits.max_height);
        assert!(limits.max_pixels.is_power_of_two());
        assert_eq!(limits.max_total_pixels, limits.max_pixels);
        assert_eq!(limits.max_frames, 1, "the texts say still images only");
        [
            format!("{} MiB", limits.max_input_bytes >> 20),
            limits.max_width.to_string(),
            format!("2^{}", limits.max_pixels.trailing_zeros()),
            format!("{} KiB", limits.max_metadata_bytes >> 10),
            format!("{} MiB", limits.max_decoded_bytes >> 20),
        ]
    }

    #[test]
    fn the_over_limit_detail_states_the_scanners_limits() {
        let [input, side, pixels, metadata, decoded] = stated_limits(&ImageLimits::DEFAULT);
        assert_eq!(
            detail(Code::ImageOverLimit),
            format!(
                "These images are above the hub's limits: still images only, no animation, and \
                 at most {input}, {side} pixels on a side, {pixels} pixels, {metadata} of \
                 metadata and {decoded} of decoding memory, which large lossless WebP images \
                 can pass. An AVIF has at most 2160 pixels on a side."
            )
        );
    }

    #[test]
    fn the_readme_states_the_scanners_limits() {
        let [input, side, pixels, metadata, decoded] = stated_limits(&ImageLimits::DEFAULT);
        let list = format!(
            "({input} of input, {side} pixels on a side, {pixels} pixels, {decoded} of decoder \
             memory, still images only, {metadata} of metadata)"
        );
        assert!(
            include_str!("../README.md").contains(&list),
            "the README does not list {list}"
        );
    }

    #[test]
    fn the_version_names_the_limits() {
        let scanner = ImageScanner::new();
        assert!(scanner.version().starts_with("ws-imaging r3 "));
        assert_eq!(scanner.version(), version_of(&ImageLimits::DEFAULT));
        assert_eq!(scanner.max_input_bytes(), 64 << 20);
    }

    /// Every field of the limits changes the version. The pattern names
    /// every field, so a field added to `ws-imaging`'s limits stops the
    /// build here until it is added below.
    #[test]
    fn a_change_of_any_limit_changes_the_version() {
        let d = ImageLimits::DEFAULT;
        let ImageLimits {
            max_input_bytes,
            max_width,
            max_height,
            max_pixels,
            max_total_pixels,
            max_decoded_bytes,
            max_frames,
            max_metadata_bytes,
        } = d;
        let changed = [
            ImageLimits {
                max_input_bytes: max_input_bytes + 1,
                ..d
            },
            ImageLimits {
                max_width: max_width + 1,
                ..d
            },
            ImageLimits {
                max_height: max_height + 1,
                ..d
            },
            ImageLimits {
                max_pixels: max_pixels + 1,
                ..d
            },
            ImageLimits {
                max_total_pixels: max_total_pixels + 1,
                ..d
            },
            ImageLimits {
                max_decoded_bytes: max_decoded_bytes + 1,
                ..d
            },
            ImageLimits {
                max_frames: max_frames + 1,
                ..d
            },
            ImageLimits {
                max_metadata_bytes: max_metadata_bytes + 1,
                ..d
            },
        ];
        let mut versions: Vec<String> = changed.iter().map(version_of).collect();
        versions.push(version_of(&d));
        let count = versions.len();
        versions.sort();
        versions.dedup();
        assert_eq!(versions.len(), count, "two limits give one version");
    }

    /// Waits until `count()` is 1, for at most ten seconds.
    async fn wait_for_one(what: &str, count: impl Fn() -> usize) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while count() != 1 {
            assert!(std::time::Instant::now() < deadline, "nothing {what}");
            tokio::task::yield_now().await;
        }
    }

    #[tokio::test]
    async fn a_turn_given_up_while_waiting_leaves_nothing() {
        let gate = ScanGate::new(NonZeroUsize::MIN);
        let a = AccountId::from_bytes([1; 16]);
        let first = gate.account_turn(a).await;
        let waiter = tokio::spawn({
            let gate = Arc::clone(&gate);
            async move { drop(gate.account_turn(a).await) }
        });
        wait_for_one("waits for a turn", || gate.waiting_for_turn()).await;
        waiter.abort();
        let _ = waiter.await;
        assert_eq!(gate.waiting_for_turn(), 0);
        drop(first);
        assert_eq!(gate.accounts(), 0);
    }
}
