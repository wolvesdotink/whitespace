//! The peaks of a file of sound, which a player draws in place of a plain
//! bar: how loud each two hundredth of it is.
//!
//! [`peaks_of`] runs once the scan has settled its verdict and freed its
//! slot, on a thread of its own. It decodes what a stranger encoded, with a
//! decoder that is not ours, so a decoder that panics or never ends costs the
//! file its peaks and nothing else.

use std::ops::Range;
use std::time::Duration;

use symphonia_codec_aac::AacDecoder;
use symphonia_core::audio::{Audio as _, Channels, GenericAudioBufferRef};
use symphonia_core::codecs::audio::well_known::CODEC_ID_AAC;
use symphonia_core::codecs::audio::{AudioCodecParameters, AudioDecoder as _};
use symphonia_core::packet::PacketRef;
use symphonia_core::units::{Duration as Ticks, Timestamp};
use tokio::runtime::Handle;
use tokio::sync::{Semaphore, oneshot};
use tokio::time::timeout;
use tracing::warn;
use ws_core::{AppState, CancellationToken};
use ws_video::{AudioInfo, VideoInput};

use crate::store::Job;
use crate::video::{Source, VIDEO_SCAN_SLOTS};

/// How many values a file has. Each is the loudest sample of its part, from 0
/// for silence to 255 for the loudest a file can hold.
const PEAKS: usize = 200;

/// How long a file may take. After that it has no peaks.
const MAX_PEAKS: Duration = Duration::from_secs(60);

/// The samples of a channel in a frame of AAC-LC.
const FRAME: usize = 1024;

/// The most bytes a frame can have: 6144 bits for each of two channels.
const MAX_FRAME_BYTES: u64 = 2 * 6144 / 8;

/// One permit for each thread that decodes. A thread that never ends keeps
/// its permit, so these are the most that can be left behind.
static THREADS: Semaphore = Semaphore::const_new(VIDEO_SCAN_SLOTS);

/// The peaks of the accepted file of sound of `job`, or `None` if it has none
/// or they take too long.
pub(crate) async fn peaks_of(state: &AppState, job: &Job) -> Option<Vec<u8>> {
    let stop = CancellationToken::new();
    // Also when this call is dropped.
    let _stop = stop.clone().drop_guard();
    let (state, job) = (state.clone(), job.clone());
    let peaks = aside(MAX_PEAKS, move || {
        let source = Source::open(&state, job.id, &stop).ok()?;
        let (info, frames) = ws_video::audio::frames(&source).ok()?;
        decode(&source, &info, &frames)
    });
    let peaks = peaks.await;
    if peaks.is_none() {
        warn!("media: a file of sound has no peaks");
    }
    peaks
}

/// What `work` answers within `limit` on a thread of its own, or `None` if it
/// panics or takes longer. No thread of the runtime, whose end would wait for
/// one that hangs.
async fn aside<T: Send + 'static>(
    limit: Duration,
    work: impl FnOnce() -> Option<T> + Send + 'static,
) -> Option<T> {
    let answer = async {
        let permit = THREADS.acquire().await.ok()?;
        let (send, answer) = oneshot::channel();
        let runtime = Handle::current();
        let thread = std::thread::Builder::new().name("peaks".to_owned());
        thread
            .spawn(move || {
                let _permit = permit;
                let _runtime = runtime.enter();
                let _ = send.send(work());
            })
            .ok()?;
        answer.await.ok()?
    };
    timeout(limit, answer).await.ok()?
}

/// The peaks of `frames` of `input`. A frame that does not decode counts as
/// silence, and a file without one that does has no peaks.
fn decode(input: &impl VideoInput, info: &AudioInfo, frames: &[Range<u64>]) -> Option<Vec<u8>> {
    let mut params = AudioCodecParameters::new();
    params
        .for_codec(CODEC_ID_AAC)
        .with_sample_rate(info.sample_rate)
        .with_channels(Channels::Discrete(info.channels.into()));
    let mut decoder = AacDecoder::try_new(&params, &Default::default()).ok()?;
    let samples = frames.len() * FRAME;
    let mut peaks = vec![0f32; PEAKS];
    let mut heard = false;
    let mut bytes = Vec::new();
    for (n, frame) in frames.iter().enumerate() {
        let size = (frame.end - frame.start).min(MAX_FRAME_BYTES);
        bytes.resize(size as usize, 0);
        input.read_at(frame.start, &mut bytes).ok()?;
        let packet = PacketRef::new(0, Timestamp::ZERO, Ticks::ZERO, &bytes);
        let Ok(GenericAudioBufferRef::F32(sound)) = decoder.decode_ref(&packet) else {
            continue;
        };
        heard = true;
        for channel in sound.iter_planes() {
            for (at, sample) in channel.iter().enumerate() {
                if let Some(peak) = peaks.get_mut((n * FRAME + at) * PEAKS / samples) {
                    *peak = peak.max(sample.abs());
                }
            }
        }
    }
    let byte = |peak: &f32| (peak.min(1.0) * 255.0).round() as u8;
    heard.then(|| peaks.iter().map(byte).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame that does not decode is silent, and the others keep their
    /// place.
    #[test]
    fn a_broken_frame_costs_only_its_own_peaks() {
        let fixtures = concat!(env!("CARGO_MANIFEST_DIR"), "/../../ws-video/tests/fixtures");
        let file = std::fs::read(format!("{fixtures}/loud_quiet.m4a")).unwrap();
        let mut copy = Vec::new();
        ws_video::audio::clean_copy(&file, &mut copy).unwrap();
        let (info, frames) = ws_video::audio::frames(&copy).unwrap();
        let whole = decode(&copy, &info, &frames).unwrap();
        // The first quarter is loud. Its frames still begin as sound, or they
        // would read as empty ones.
        for frame in &frames[..frames.len() / 4] {
            copy[frame.start as usize + 1..frame.end as usize].fill(0xff);
        }
        let broken = decode(&copy, &info, &frames).unwrap();
        // An encoder begins with silence.
        assert!(whole[5..45].iter().all(|peak| *peak > 200));
        assert_eq!(broken[..45], [0; 45]);
        assert_eq!(broken[55..], whole[55..]);
    }

    /// A decoder that panics, and one that never ends, answer nothing, and the
    /// next one gets its turn.
    #[tokio::test]
    async fn work_that_panics_or_hangs_ends_with_nothing() {
        let long = Duration::from_secs(3600);
        for _ in 0..=VIDEO_SCAN_SLOTS {
            assert_eq!(
                aside(long, || -> Option<()> { panic!("a broken file") }).await,
                None
            );
        }
        let (release, held) = std::sync::mpsc::channel::<()>();
        let hangs = aside(Duration::from_millis(1), move || held.recv().ok());
        assert_eq!(hangs.await, None);
        assert_eq!(aside(long, || Some(1)).await, Some(1));
        drop(release);
    }
}
