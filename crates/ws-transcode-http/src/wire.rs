//! What goes over the connection: the line of a job, and the frames of the
//! answer.

use serde::{Deserialize, Serialize};

/// Where the hub posts a job.
pub const PATH: &str = "/jobs";

/// The longest line of a job, with its end. The times of 2,045 cuts take a
/// third of it.
pub const MAX_LINE_BYTES: usize = 64 * 1024;

/// What the service is to make of a video. It names no account, no post and
/// no content id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Job {
    /// How many bytes the original has, which follow the line.
    pub size: u64,
    /// What to make, in the order of the answer.
    pub renditions: Vec<Asked>,
    /// Where each rendition needs a key picture beside its first one: the
    /// first picture at or after each time, in microseconds from the first
    /// picture the file holds. `ws_video::cuts` gives them.
    pub cuts: Vec<u64>,
}

/// One rendition to make.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asked {
    /// The width in pixels.
    pub width: u32,
    /// The height in pixels.
    pub height: u32,
    /// The quality that x264 holds (`crf`): a lower number looks better and
    /// takes more bytes.
    pub crf: u8,
    /// The bit rate above which the quality gives way, with a buffer of two
    /// seconds of it.
    pub max_bps: u64,
}

impl Job {
    /// The job as one line of JSON with its end, or `None` if that is longer
    /// than [`MAX_LINE_BYTES`].
    pub fn to_line(&self) -> Option<Vec<u8>> {
        let mut line = serde_json::to_vec(self).ok()?;
        line.push(b'\n');
        (line.len() <= MAX_LINE_BYTES).then_some(line)
    }

    /// Reads the line, with its end or without. A field this version does not
    /// know refuses it: the service cannot do what it does not understand.
    ///
    /// It checks the form alone. The service bounds the line before, and checks
    /// each value before it uses one.
    pub fn from_line(line: &[u8]) -> Option<Self> {
        serde_json::from_slice(line).ok()
    }
}

/// Why the service gives a job up. The numbers go over the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GivenUp {
    /// The original cannot be read or decoded.
    Unreadable = 1,
    /// What came of it is no clean copy.
    Unclean = 2,
    /// It took more time, memory or space than a job gets.
    OverLimit = 3,
    /// Any other fault of the service.
    Fault = 4,
}

impl GivenUp {
    const ALL: [Self; 4] = [
        Self::Unreadable,
        Self::Unclean,
        Self::OverLimit,
        Self::Fault,
    ];

    /// What a log says.
    pub const fn text(self) -> &'static str {
        match self {
            Self::Unreadable => "the service cannot read the original",
            Self::Unclean => "the service made no clean copy",
            Self::OverLimit => "the job took more than the service gives it",
            Self::Fault => "the service has a fault",
        }
    }
}

/// A part of the answer. On the wire it is a head of [`Frame::HEAD_BYTES`]
/// bytes: its kind, a detail, and how many bytes follow, the highest first.
/// Only the MP4 of a rendition follows a head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frame {
    /// The job goes on. The service sends it every [`WORKING_SECS`] seconds.
    Working,
    /// The MP4 of a rendition follows.
    Rendition {
        /// Its place in [`Job::renditions`], from 0.
        number: u8,
        /// How many bytes it has.
        size: u32,
    },
    /// The job ends without a result.
    GivenUp(GivenUp),
    /// Every rendition was sent.
    Done,
}

/// How often the service says that it still works, in seconds.
pub const WORKING_SECS: u64 = 10;

impl Frame {
    /// How many bytes a head has.
    pub const HEAD_BYTES: usize = 6;

    /// The head of the frame.
    pub fn head(self) -> [u8; Self::HEAD_BYTES] {
        let (kind, detail, size) = match self {
            Self::Working => (0, 0, 0),
            Self::Rendition { number, size } => (1, number, size),
            Self::GivenUp(why) => (2, why as u8, 0),
            Self::Done => (3, 0, 0),
        };
        let [a, b, c, d] = size.to_be_bytes();
        [kind, detail, a, b, c, d]
    }

    /// Reads a head, or `None` if no service of this version writes it.
    pub(crate) fn read(head: &[u8]) -> Option<Self> {
        let [kind, detail, a, b, c, d] = *head else {
            return None;
        };
        let size = u32::from_be_bytes([a, b, c, d]);
        match (kind, detail, size) {
            (0, 0, 0) => Some(Self::Working),
            (1, number, size) => Some(Self::Rendition { number, size }),
            (2, code, 0) => {
                let mut all = GivenUp::ALL.into_iter();
                all.find(|why| *why as u8 == code).map(Self::GivenUp)
            }
            (3, 0, 0) => Some(Self::Done),
            _ => None,
        }
    }
}
