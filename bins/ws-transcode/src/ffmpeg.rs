//! The one process of a job that decodes the video.

use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Child, Command, Stdio};

use rustix::io::FdFlags;
use rustix::process::{Pid, Resource, Rlimit, Signal};
use ws_transcode_http::{Asked, GivenUp, Job};
use ws_video::MAX_FILE_BYTES;

use crate::answer::Answer;
use crate::{End, Scratch};

/// What ffmpeg reads: one demuxer, one decoder, and its standard input as the
/// only place, so no address or name in the file leads anywhere. Without the
/// edit list the times are those that the cuts count in.
const INPUT: &str = "-nostdin -v quiet -protocol_whitelist fd -ignore_editlist 1 -f mov \
    -threads 2 -c:v h264 -i fd:";

/// How every rendition is encoded. The key pictures are the first and those at
/// the cuts, and no others.
const ENCODER: &str = "-c:v libx264 -preset veryfast -profile:v main -pix_fmt yuv420p \
    -threads 2 -sc_threshold 0 -g 9999";

/// How ffmpeg ends when the disk is full: the low byte of `-ENOSPC`.
const FULL_DISK: i32 = 228;

/// Has ffmpeg write the renditions of `original`, each into its file.
pub(crate) fn convert(
    ffmpeg: &Path,
    job: &Job,
    original: Scratch,
    files: &[Scratch],
    answer: &mut Answer<'_, impl Write>,
) -> Result<(), End> {
    let mut command = Command::new(ffmpeg);
    command.args(INPUT.split_whitespace());
    let cuts = seconds(&job.cuts);
    for (asked, file) in job.renditions.iter().zip(files) {
        // The child gets this file beside its standard streams.
        rustix::io::fcntl_setfd(&file.0, FdFlags::empty()).map_err(io::Error::from)?;
        command.args(output(asked, &cuts).split_whitespace());
        command.args(["-fd", &file.0.as_raw_fd().to_string(), "fd:"]);
    }
    // What it says could tell of the video, so nobody hears it.
    command.stdout(Stdio::null()).stderr(Stdio::null());
    command.stdin(original.0).env_clear().current_dir("/");
    let mut child = Family(command.process_group(0).spawn()?);
    // No file of a job is larger than the largest original.
    let (current, maximum) = (Some(MAX_FILE_BYTES), Some(MAX_FILE_BYTES));
    let most = Rlimit { current, maximum };
    let pid = Pid::from_child(&child.0);
    rustix::process::prlimit(Some(pid), Resource::Fsize, most).map_err(io::Error::from)?;
    let status = answer.until(|| child.0.try_wait().transpose())??;
    // KILL is the kernel, when the job is out of memory.
    let over = [Signal::XFSZ, Signal::KILL].map(|signal| Some(signal.as_raw()));
    match status.signal() {
        _ if status.success() => Ok(()),
        _ if status.code() == Some(FULL_DISK) => Err(End::GivenUp(GivenUp::OverLimit)),
        by if over.contains(&by) => Err(End::GivenUp(GivenUp::OverLimit)),
        _ => Err(End::GivenUp(GivenUp::Unreadable)),
    }
}

/// The arguments for one rendition but its file: the pictures at the size
/// asked for and nothing else of the original.
fn output(asked: &Asked, cuts: &str) -> String {
    let (width, height) = (asked.width, asked.height);
    let (average, highest) = (asked.average_bps, asked.max_bps);
    let buffer = highest.saturating_mul(2); // two seconds, as ws-video judges it
    format!(
        "-map 0:v:0 -map_metadata -1 -map_chapters -1 {ENCODER} -force_key_frames 0{cuts} \
         -vf setpts=PTS-STARTPTS,fps='min(30,source_fps)',scale={width}:{height}:reset_sar=1 \
         -b:v {average} -maxrate {highest} -bufsize {buffer} -f mp4"
    )
}

/// The cuts as ffmpeg reads times, each after a comma.
fn seconds(cuts: &[u64]) -> String {
    let text = |cut: &u64| format!(",{}.{:06}", cut / 1_000_000, cut % 1_000_000);
    cuts.iter().map(text).collect()
}

/// A process and all it started. None of them outlives this.
struct Family(Child);

impl Drop for Family {
    fn drop(&mut self) {
        // Nobody is left in it after a good end.
        let _ = rustix::process::kill_process_group(Pid::from_child(&self.0), Signal::KILL);
        let _ = self.0.wait();
    }
}
