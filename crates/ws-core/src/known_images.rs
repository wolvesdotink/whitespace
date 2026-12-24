//! How a module asks a list of known pictures of child abuse about a picture,
//! see `docs/decisions/0010-known-images.md`.

use std::future::Future;
use std::pin::Pin;

use ws_protocol::ContentId;

/// What a list says of a picture it knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownImage {
    /// The name of the list.
    pub list: String,
    /// What the list calls this kind of picture, also a word of its own that
    /// the hub does not know: a person looks at it in any case.
    pub category: String,
    /// Whether the fingerprint is the one on the list, and not only close.
    pub exact: bool,
}

/// A picture the hub holds that a list knows. No person said yet that the match
/// is none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchedImage {
    /// The content id of the picture.
    pub content_id: ContentId,
    /// What the list says of it.
    pub known: KnownImage,
}

/// Content that shows a picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShowsImage {
    /// The post with this id.
    Post(ContentId),
    /// The story with this id.
    Story(ContentId),
    /// The page of a person, an organisation or a project whose picture this is.
    /// It is withheld alone, and the page stays.
    Picture(ContentId),
}

/// The list gave no answer the hub understands. The detail is for the log and
/// names no picture.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the list of known pictures did not answer: {0}")]
pub struct ScannerError(pub String);

/// The future of [`ModerationScanner::find`].
pub type ScannerFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Option<KnownImage>, ScannerError>> + Send + 'a>>;

/// Asks a list of known pictures. It gets fingerprints alone: no picture, no
/// content id, no account and no address. A match hides the picture until a
/// person decided, and decides nothing itself. A hub without one asks nobody.
pub trait ModerationScanner: Send + Sync + 'static {
    /// Whether one of `fingerprints`, the PDQ hashes of one picture, is close
    /// to one on the list. The caller stops waiting after a while and asks
    /// again later, so it may ask for the same picture more than once.
    fn find<'a>(&'a self, fingerprints: &'a [[u8; 32]]) -> ScannerFuture<'a>;
}

#[cfg(any(test, feature = "testing"))]
pub use double::TestList;

#[cfg(any(test, feature = "testing"))]
mod double {
    use std::sync::{Mutex, PoisonError};

    use super::{KnownImage, ModerationScanner, ScannerError, ScannerFuture};

    /// A list for tests, in memory. It holds what a test puts on it.
    #[derive(Debug, Default)]
    pub struct TestList {
        state: Mutex<State>,
    }

    #[derive(Debug, Default)]
    struct State {
        known: Vec<[u8; 32]>,
        failing: Vec<[u8; 32]>,
        away: bool,
        asked: usize,
    }

    impl TestList {
        fn state(&self) -> std::sync::MutexGuard<'_, State> {
            self.state.lock().unwrap_or_else(PoisonError::into_inner)
        }

        /// Puts a fingerprint on the list.
        pub fn add(&self, fingerprint: [u8; 32]) {
            self.state().known.push(fingerprint);
        }

        /// From now on the list gives no answer about this fingerprint.
        pub fn fail_for(&self, fingerprint: [u8; 32]) {
            self.state().failing.push(fingerprint);
        }

        /// Whether the list is away from now on, for every fingerprint.
        pub fn set_away(&self, away: bool) {
            self.state().away = away;
        }

        /// How many times it was asked, answered or not.
        pub fn asked(&self) -> usize {
            self.state().asked
        }
    }

    impl ModerationScanner for TestList {
        fn find<'a>(&'a self, fingerprints: &'a [[u8; 32]]) -> ScannerFuture<'a> {
            let mut state = self.state();
            state.asked = state.asked.saturating_add(1);
            let known = fingerprints.iter().any(|one| state.known.contains(one));
            let fails = fingerprints.iter().any(|one| state.failing.contains(one));
            let answer = if state.away || fails {
                Err(ScannerError("the test list fails".to_owned()))
            } else {
                Ok(known.then(|| KnownImage {
                    list: "test list".to_owned(),
                    category: "test".to_owned(),
                    exact: true,
                }))
            };
            Box::pin(async move { answer })
        }
    }
}
