//! The request of the hub up to the video. Only one client speaks to us, so
//! this reads what it writes and refuses all else.

use std::io::{BufRead, Read};
use std::ops::RangeInclusive;

use ws_transcode_http::{Job, MAX_LINE_BYTES, PATH};
use ws_video::{MAX_BITRATE_BPS, MAX_DIMENSION, MAX_FILE_BYTES, MAX_OBJECTS};

/// The most bytes before the line of the job. The hub sends about a hundred.
const MAX_HEAD_BYTES: u64 = 4 * 1024;

/// For three, ffmpeg took 260 of the 1024 megabytes a job may have.
const MAX_RENDITIONS: usize = 4;

/// What x264 takes at 8 bits. 0 is lossless, which the Main profile has not.
const CRF: RangeInclusive<u8> = 1..=51;

/// Reads the head and the line, and leaves the video. `None` if they are not
/// those of a job.
pub(crate) fn read(input: &mut impl BufRead) -> Option<Job> {
    let mut head = Vec::new();
    let mut limited = input.by_ref().take(MAX_HEAD_BYTES);
    while !head.ends_with(b"\r\n\r\n") {
        if limited.read_until(b'\n', &mut head).ok()? == 0 {
            return None;
        }
    }
    let head = String::from_utf8(head).ok()?;
    let head = head.strip_prefix(&format!("POST {PATH} HTTP/1.1\r\n"))?;
    let mut lines = head.lines();
    let length = lines.find_map(|line| line.strip_prefix("content-length: "))?;

    let mut line = Vec::new();
    let most = u64::try_from(MAX_LINE_BYTES).ok()?;
    input.take(most).read_until(b'\n', &mut line).ok()?;
    let job = Job::from_line(line.strip_suffix(b"\n")?)?;
    let whole = job.size.checked_add(u64::try_from(line.len()).ok()?)?;
    (length.parse() == Ok(whole) && is_possible(&job)).then_some(job)
}

/// Whether this version was made for such a job. It looks at what the hub
/// decides: a `400` is no try, so a video whose file could bring one about would
/// come back for ever. Times that no picture has make ffmpeg fail, or give key
/// pictures that the hub refuses.
fn is_possible(job: &Job) -> bool {
    (1..=MAX_FILE_BYTES).contains(&job.size)
        && (1..=MAX_RENDITIONS).contains(&job.renditions.len())
        && job
            .renditions
            .iter()
            .all(|asked| CRF.contains(&asked.crf) && (1..=MAX_BITRATE_BPS).contains(&asked.max_bps))
        && job.cuts.len() < MAX_OBJECTS
}

/// Whether ffmpeg is to see the sizes asked for. They follow the shape of the
/// pixels, which a file can stretch to a side of 65535.
pub(crate) fn has_possible_sizes(job: &Job) -> bool {
    let side = |pixels: u32| (16..=MAX_DIMENSION).contains(&pixels) && pixels.is_multiple_of(2);
    let mut asked = job.renditions.iter();
    asked.all(|asked| side(asked.width) && side(asked.height))
}
