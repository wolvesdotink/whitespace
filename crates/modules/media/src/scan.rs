//! Step 3 of the publish gate of section 8 of `docs/protocol/storage.md`:
//! the scan of every object a manifest lists.
//!
//! What a scan is. The hub scans an object by its media type, whatever its
//! role: section 8 makes no exception for previews, renditions or roles it
//! does not know. An entry of type JPEG, PNG or WebP is fetched from the
//! hosted provider, verified against its content id and size, and inspected
//! with `ws-imaging` as the type the entry declares, which is the type a
//! viewer decodes it as (section 7.1). Every other type, AVIF and HEIC
//! included, which `ws-imaging` cannot decode yet, is refused with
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
//! Where the work runs. A registration scans its objects one after the
//! other, inside the request, each on a blocking thread
//! (`tokio::task::spawn_blocking`), never on a thread of the async runtime.
//! Before it fetches an object, it takes a [`ScanTurn`] from the
//! [`ScanGate`]: first the turn of its account, of which there is one, then
//! one of the hub's scan slots. So one account scans one object at a time
//! however many registrations it sends, and the slots go to the waiting
//! accounts in turn, because each account has at most one waiter at the
//! slots. The bounds hold per process.

use std::collections::HashMap;
use std::fmt;
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::{OwnedMutexGuard, OwnedSemaphorePermit, Semaphore};
use ws_imaging::{ImageType, Limits as ImageLimits, MediaProcessor, Refusal, RustProcessor};
use ws_protocol::{AccountId, MediaType};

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
pub const SCANNER_REVISION: u32 = 1;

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

    /// Scans `bytes`, declared as `declared`. Synchronous and CPU-bound.
    ///
    /// # Errors
    ///
    /// The scanner's [`Refusal`].
    fn scan(&self, bytes: &[u8], declared: ImageType) -> Result<(), Refusal>;
}

/// The [`Scanner`] of the hub: [`RustProcessor::inspect`] with the default
/// limits of `ws-imaging`, which refuse animation, location and personal
/// metadata among others (see its README).
pub struct ImageScanner {
    processor: RustProcessor,
    version: String,
}

impl ImageScanner {
    /// The scanner with the default limits of `ws-imaging`.
    pub fn new() -> Self {
        let limits = ImageLimits::DEFAULT;
        Self {
            processor: RustProcessor::new(limits),
            version: format!("ws-imaging r{SCANNER_REVISION} {limits:?}"),
        }
    }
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

    fn scan(&self, bytes: &[u8], declared: ImageType) -> Result<(), Refusal> {
        self.processor.inspect(bytes, declared).map(|_| ())
    }
}

impl fmt::Debug for dyn Scanner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Scanner")
            .field("version", &self.version())
            .finish()
    }
}

/// The image type the hub scans an entry of `media_type` as, or `None`
/// for a type it does not scan yet.
pub(crate) const fn scanned_type(media_type: MediaType) -> Option<ImageType> {
    match media_type {
        MediaType::Jpeg => Some(ImageType::Jpeg),
        MediaType::Png => Some(ImageType::Png),
        MediaType::Webp => Some(ImageType::Webp),
        MediaType::Avif
        | MediaType::Heic
        | MediaType::Mp4
        | MediaType::QuickTime
        | MediaType::Mp2t
        | MediaType::HlsPlaylist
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
    /// The verdict for a scanner's answer.
    pub(crate) fn of(answer: &Result<(), Refusal>) -> Self {
        match answer {
            Ok(()) => Self::Accepted,
            Err(refusal) => Self::Refused(refusal_code(refusal)),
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

/// The detail of a refusal with `code`, one of [`Code::IMAGE`]: what the
/// composer fixes. It names no byte of the file.
pub(crate) const fn detail(code: Code) -> &'static str {
    match code {
        Code::MediaTypeNotSupported => "The hub accepts only JPEG, PNG and WebP images for now.",
        Code::ImageTypeMismatch => {
            "These objects are not images of the media type their entries declare."
        }
        Code::ImageOverLimit => {
            "These images are above the hub's limits: at most 64 MiB, 16384 pixels on a side, \
             2^26 pixels and 64 KiB of metadata, and one frame."
        }
        Code::ImageTruncated => "These images end before their data does. Upload them whole.",
        Code::ImageTrailingData => "Bytes follow the end of these images. Remove them.",
        Code::ImageMalformed => {
            "These images do not decode, or are of a kind the hub refuses, \
             such as a progressive JPEG. Encode them again as baseline JPEG, PNG or WebP."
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
        _ => "The hub refused these objects.",
    }
}

/// The problem code for a refusal of the scanner. `Refusal` may gain
/// variants; the hub refuses an image for a reason it does not know as
/// malformed, never accepts it.
fn refusal_code(refusal: &Refusal) -> Code {
    match refusal {
        Refusal::TypeMismatch { .. } => Code::ImageTypeMismatch,
        Refusal::UnsupportedType(_) => Code::MediaTypeNotSupported,
        Refusal::OverLimit(_) => Code::ImageOverLimit,
        Refusal::Truncated => Code::ImageTruncated,
        Refusal::TrailingData => Code::ImageTrailingData,
        Refusal::UnsupportedOrientation => Code::ImageUnsupportedOrientation,
        Refusal::LocationMetadata => Code::ImageLocationMetadata,
        Refusal::PersonalMetadata(_) => Code::ImagePersonalMetadata,
        Refusal::Malformed(_) => Code::ImageMalformed,
        _ => Code::ImageMalformed,
    }
}

/// The scan slots of the hub and the turn of each account, see the module
/// docs.
pub(crate) struct ScanGate {
    slots: Arc<Semaphore>,
    accounts: Mutex<HashMap<AccountId, Arc<tokio::sync::Mutex<()>>>>,
    /// Turns asked for and not granted yet.
    waiting: AtomicUsize,
}

impl fmt::Debug for ScanGate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScanGate")
            .field("free_slots", &self.slots.available_permits())
            .field("waiting", &self.waiting.load(Ordering::SeqCst))
            .finish()
    }
}

/// The right to run one scan: the turn of an account and a slot of the
/// hub. Dropping it frees both.
pub(crate) struct ScanTurn {
    _slot: OwnedSemaphorePermit,
    _account: AccountTurn,
}

/// The turn of one account. On drop it removes the account's entry once
/// nobody else holds or waits for it, so the map holds only accounts that
/// scan or wait.
struct AccountTurn {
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

/// Counts a turn as waiting until it is granted or given up.
struct Waiting<'a>(&'a AtomicUsize);

impl<'a> Waiting<'a> {
    fn new(counter: &'a AtomicUsize) -> Self {
        counter.fetch_add(1, Ordering::SeqCst);
        Self(counter)
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl ScanGate {
    /// A gate with `slots` scan slots.
    pub(crate) fn new(slots: NonZeroUsize) -> Arc<Self> {
        Arc::new(Self {
            slots: Arc::new(Semaphore::new(slots.get())),
            accounts: Mutex::new(HashMap::new()),
            waiting: AtomicUsize::new(0),
        })
    }

    /// Waits for the turn of `account` and then for a slot. A future
    /// dropped while it waits gives up its place.
    pub(crate) async fn turn(self: &Arc<Self>, account: AccountId) -> Result<ScanTurn, Failure> {
        let _waiting = Waiting::new(&self.waiting);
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
        let slot = Arc::clone(&self.slots)
            .acquire_owned()
            .await
            .map_err(|_| Failure::Internal("the scan slots were closed"))?;
        Ok(ScanTurn {
            _slot: slot,
            _account: turn,
        })
    }

    /// Turns asked for and not granted yet.
    #[cfg(test)]
    pub(crate) fn waiting(&self) -> usize {
        self.waiting.load(Ordering::SeqCst)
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
    fn verdicts_keep_their_text() {
        for verdict in
            std::iter::once(Verdict::Accepted).chain(Code::IMAGE.into_iter().map(Verdict::Refused))
        {
            assert_eq!(Verdict::parse(verdict.as_str()), Some(verdict));
        }
        assert_eq!(Verdict::parse("over_limit"), None);
        assert_eq!(Verdict::parse(""), None);
    }

    #[test]
    fn only_jpeg_png_and_webp_are_scanned() {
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
            assert_eq!(scanned_type(media_type), expected, "{code}");
        }
    }

    #[test]
    fn the_version_names_the_limits() {
        let scanner = ImageScanner::new();
        assert!(scanner.version().starts_with("ws-imaging r1 "));
        assert!(scanner.version().contains("max_frames: 1"));
        assert_eq!(scanner.max_input_bytes(), 64 << 20);
    }

    /// Waits until a turn waits, for at most ten seconds.
    async fn wait_for_a_waiter(gate: &ScanGate) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while gate.waiting() == 0 {
            assert!(std::time::Instant::now() < deadline, "no turn waits");
            tokio::task::yield_now().await;
        }
    }

    #[tokio::test]
    async fn one_account_scans_one_object_at_a_time() {
        let gate = ScanGate::new(NonZeroUsize::new(2).unwrap_or(NonZeroUsize::MIN));
        let a = AccountId::from_bytes([1; 16]);
        let b = AccountId::from_bytes([2; 16]);
        let first = gate.turn(a).await.unwrap_or_else(|err| panic!("{err:?}"));
        let waiting = tokio::spawn({
            let gate = Arc::clone(&gate);
            async move { gate.turn(a).await.map(drop) }
        });
        wait_for_a_waiter(&gate).await;
        // Another account gets the second slot while the first waits.
        let other = gate.turn(b).await.unwrap_or_else(|err| panic!("{err:?}"));
        assert_eq!(gate.waiting(), 1);
        drop(other);
        drop(first);
        waiting
            .await
            .unwrap_or_else(|err| panic!("{err}"))
            .unwrap_or_else(|err| panic!("{err:?}"));
        assert_eq!(gate.waiting(), 0);
        assert_eq!(gate.accounts(), 0, "the map keeps no idle account");
    }

    #[tokio::test]
    async fn a_turn_given_up_while_waiting_leaves_nothing() {
        let gate = ScanGate::new(NonZeroUsize::MIN);
        let a = AccountId::from_bytes([1; 16]);
        let first = gate.turn(a).await.unwrap_or_else(|err| panic!("{err:?}"));
        let waiter = tokio::spawn({
            let gate = Arc::clone(&gate);
            async move { gate.turn(a).await.map(drop) }
        });
        wait_for_a_waiter(&gate).await;
        waiter.abort();
        let _ = waiter.await;
        assert_eq!(gate.waiting(), 0);
        drop(first);
        assert_eq!(gate.accounts(), 0);
    }
}
