//! Converts one video for the hub, by decision record 0008: a job from one
//! stream, the frames of the answer to another. systemd starts the program for
//! each connection, which is its standard input and output.
//!
//! [`walls::stand`] comes first: the program works only where nothing it starts
//! could reach another job or open a connection. [`Service::run`] is one job.
//! When it returns, no process of ffmpeg's group is left, and no file ever had a
//! name. Nothing it reports says anything about the video.

// Bytes from strangers reach this crate. In code outside tests, no index,
// slice, arithmetic, cast or call in the lists of clippy.toml may panic or
// wrap: use get, checked_*, try_from and iterators. See docs/engineering.md,
// "Types that refuse wrong states".
#![cfg_attr(
    not(test),
    warn(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::string_slice,
        clippy::disallowed_methods,
        clippy::disallowed_macros
    )
)]

mod answer;
mod ffmpeg;
mod request;
pub mod walls;

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, Write};
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::time::Duration;

use rustix::fs::{Mode, OFlags};
use ws_transcode_http::{Frame, GivenUp, Job, WORKING_SECS};
use ws_video::{POST_MAX_DURATION_SECS, Refusal, VideoInput, clean_copy};

use answer::Answer;

/// A rendition may be a picture longer than the longest original.
const MAX_SECS: u32 = POST_MAX_DURATION_SECS + 1;

/// When the hub gives up the longest video.
const JOB_SECS: u64 = 120 + 10 * POST_MAX_DURATION_SECS as u64;

/// How a connection ended without renditions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum End {
    /// It was no job this version knows. Nothing was tried.
    #[error("the request is no job of this version")]
    NoJob,
    /// The hub closed the connection, or it broke.
    #[error("the hub is gone")]
    Gone,
    /// The hub was told why.
    #[error("{}", .0.text())]
    GivenUp(GivenUp),
}

/// What a job gets.
pub struct Service {
    /// The program that converts, by its whole path.
    pub ffmpeg: PathBuf,
    /// Where the files without a name lie, on a disk and not in memory.
    pub folder: PathBuf,
    /// The longest a job takes.
    pub limit: Duration,
    /// How often the hub hears that the job goes on.
    pub working: Duration,
}

impl Service {
    /// The service with this ffmpeg.
    pub fn new(ffmpeg: PathBuf) -> Self {
        Self {
            ffmpeg,
            // Not /tmp, which may be memory.
            folder: "/var/tmp".into(),
            limit: Duration::from_secs(JOB_SECS),
            working: Duration::from_secs(WORKING_SECS),
        }
    }

    /// Does the job that `input` holds and answers it on `output`.
    ///
    /// Where it returns early, a thread may still wait for `input`. The caller
    /// closes the connection or ends the process.
    pub fn run(&self, input: impl Read + Send + 'static, output: impl Write) -> Result<(), End> {
        let mut input = BufReader::new(input);
        let mut answer = Answer::new(output, self);
        let Some(job) = request::read(&mut input) else {
            answer.send(&b"HTTP/1.1 400 Bad Request\r\n\r\n"[..])?;
            return Err(End::NoJob);
        };
        answer.send(&b"HTTP/1.1 200 OK\r\n\r\n"[..])?;
        let done = self.convert(&job, input, &mut answer);
        if let Err(End::GivenUp(why)) = done {
            answer.send(&Frame::GivenUp(why).head()[..])?;
        }
        done
    }

    fn convert(
        &self,
        job: &Job,
        input: impl Read + Send + 'static,
        answer: &mut Answer<'_, impl Write>,
    ) -> Result<(), End> {
        if !request::has_possible_sizes(job) {
            return Err(End::GivenUp(GivenUp::OverLimit));
        }
        let size = job.size;
        let mut original = self.scratch()?;
        let original = answer.during(move || {
            if io::copy(&mut input.take(size), &mut original.0)? < size {
                return Err(End::Gone);
            }
            original.0.rewind()?;
            Ok(original)
        })?;
        let empty = job.renditions.iter().map(|_| self.scratch());
        let files: Vec<_> = empty.collect::<io::Result<_>>()?;
        ffmpeg::convert(&self.ffmpeg, job, original, &files, answer)?;

        let mut copies = Vec::new();
        for file in files {
            let mut copy = self.scratch()?;
            copies.push(answer.during(move || {
                clean_copy(&file, MAX_SECS, &mut copy.0).map_err(|refusal| match refusal {
                    Refusal::Io(_) => End::GivenUp(GivenUp::Fault),
                    _ => End::GivenUp(GivenUp::Unclean),
                })?;
                copy.0.rewind()?;
                Ok(copy)
            })?);
        }
        for (number, copy) in (0..).zip(copies) {
            // The limit on what ffmpeg writes is far below that of a `u32`.
            let size = u32::try_from(copy.len()).unwrap_or(u32::MAX);
            answer.send(&Frame::Rendition { number, size }.head()[..])?;
            answer.send(copy.0)?;
        }
        answer.send(&Frame::Done.head()[..])
    }

    fn scratch(&self) -> io::Result<Scratch> {
        // EXCL: nothing can give it a name later either.
        let flags = OFlags::TMPFILE | OFlags::EXCL | OFlags::RDWR | OFlags::CLOEXEC;
        let file = rustix::fs::open(&self.folder, flags, Mode::RUSR | Mode::WUSR)?;
        Ok(Scratch(file.into()))
    }
}

/// A file of the job, or a process, failed.
impl From<io::Error> for End {
    fn from(error: io::Error) -> Self {
        use io::ErrorKind::{FileTooLarge, QuotaExceeded, StorageFull};
        Self::GivenUp(match error.kind() {
            StorageFull | QuotaExceeded | FileTooLarge => GivenUp::OverLimit,
            _ => GivenUp::Fault,
        })
    }
}

/// A file that has no name and is gone once nobody holds it, also after a kill.
struct Scratch(File);

impl VideoInput for Scratch {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        self.0.read_exact_at(buf, offset)
    }

    fn len(&self) -> u64 {
        self.0.metadata().map_or(0, |data| data.len())
    }
}
