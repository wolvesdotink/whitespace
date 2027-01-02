//! A video that no clean copy can hold, such as one in HEVC or in 4K, for a
//! device that has a decoder and an encoder but no reader and no writer of MP4:
//! a browser.
//!
//! [`source`] says what to give the decoder. The device encodes what comes out
//! as H.264 and puts these pictures behind the source, one after the other.
//! [`clean_copy`] then writes the copy from both: the new pictures, and the
//! sound of the source as it was. The hub judges it as any other copy.

use std::sync::Arc;

use crate::copy::{cut, rescale};
use crate::error::{Limit, Refusal};
use crate::parse::{
    Codec, Duration, Edit, Medium, Movie, Picture, Sample, Track, read_avcc, read_source,
    stated_matrix,
};
use crate::{ColourDesc, MAX_SEGMENT_BYTES, Rotation, VideoDesc, VideoInput};

/// The ticks of the times in this module.
const MICROS: u32 = 1_000_000;

/// The pictures of a file, for a decoder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// The codec as RFC 6381 writes it, such as `hvc1.1.6.L153.90`.
    pub codec: String,
    /// What the decoder needs before the first picture: the body of `hvcC` or
    /// `avcC`.
    pub description: Vec<u8>,
    /// The width in pixels that a player shows, before it turns the picture.
    pub width: u32,
    /// The height, as the width.
    pub height: u32,
    /// How a player turns the picture.
    pub rotation: Rotation,
    /// Whether a colour has more than 8 bits.
    pub deep: bool,
    /// The colours that the file states beside the pictures. A decoder needs
    /// them where the pictures state none.
    pub colour: Option<ColourDesc>,
    /// How long the video plays, in microseconds.
    pub micros: u64,
    /// The pictures in the order of decoding. The first is a key picture.
    pub pictures: Vec<SourcePicture>,
}

/// A picture of the source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourcePicture {
    /// Where its bytes start in the file.
    pub at: u64,
    /// How many bytes it has.
    pub size: u32,
    /// When it is shown, in microseconds from the start of the video. Below 0
    /// for one that only others need.
    pub micros: i64,
    /// Whether decoding can start here.
    pub key: bool,
}

/// What the encoder of the device made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Encoded {
    /// The body of `avcC`.
    pub description: Vec<u8>,
    /// The width of the pictures in pixels, which are not turned yet.
    pub width: u32,
    /// The height, as the width.
    pub height: u32,
    /// The colours that the encoder states.
    pub colour: Option<ColourDesc>,
    /// The pictures in the order of decoding, which is that of their bytes.
    pub pictures: Vec<EncodedPicture>,
}

/// A picture that the encoder made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EncodedPicture {
    /// How many bytes it has.
    pub size: u32,
    /// When it is shown, in microseconds from the start of the video.
    pub micros: u64,
}

/// Reads the pictures of `input`, in H.264 or HEVC, that the edit list shows, and
/// those before them that a decoder needs.
pub fn source(
    input: &(impl VideoInput + ?Sized),
    max_duration_secs: u32,
) -> Result<Source, Refusal> {
    let crate::parse::Source {
        timescale,
        mut pictures,
        mut sound,
    } = read_source(input)?;
    cut(&mut pictures, timescale, 0)?;
    let lasts = Duration::new(pictures.edit.lasts, timescale)?;
    let mut tracks = vec![(&pictures.edit, lasts)];
    if let Some(sound) = &mut sound {
        cut(sound, timescale, 1)?;
        let end = sound.samples.last().map_or(0, Sample::end).unsigned_abs();
        tracks.push((&sound.edit, Duration::new(end, sound.played.timescale)?));
    }
    // The copy keeps these times, so a device hears before the work and not
    // after it that the hub takes none with them.
    for (edit, played) in tracks {
        let wait = Duration {
            ticks: edit.wait,
            timescale,
        };
        let ends = Duration::new(edit.wait.saturating_add(edit.lasts), timescale)?;
        let times = [played, Duration::new(edit.lasts, timescale)?, ends];
        if times.iter().any(|time| time.exceeds(max_duration_secs)) {
            return Err(Refusal::OverLimit(Limit::Duration));
        }
        if wait.exceeds(1) || !times.iter().all(|time| time.agrees_with(lasts)) {
            return Err(Refusal::Malformed("the durations disagree"));
        }
    }
    let start = i64::from(pictures.edit.start);
    let ticks = pictures.played.timescale;
    let micros = |sample: &Sample| {
        let shown = sample.shown().saturating_sub(start);
        let size = i64::try_from(rescale(shown.unsigned_abs(), ticks, MICROS, false));
        size.map(|size| {
            if shown < 0 {
                size.saturating_neg()
            } else {
                size
            }
        })
        .map_err(|_| Refusal::OverLimit(Limit::Duration))
    };
    let places = pictures.samples.iter().map(|sample| {
        // The device holds one of these in memory.
        if u64::from(sample.source_size) > MAX_SEGMENT_BYTES {
            return Err(Refusal::OverLimit(Limit::UnitSize));
        }
        Ok(SourcePicture {
            at: sample.at,
            size: sample.source_size,
            micros: micros(sample)?,
            key: sample.sync,
        })
    });
    let places = places.collect::<Result<_, _>>()?;
    let codec = pictures.codec;
    Ok(Source {
        codec: codec.codec,
        description: codec.description,
        width: codec.width,
        height: codec.height,
        rotation: codec.rotation,
        deep: codec.deep,
        colour: codec.colour,
        // Over the ticks of the pictures, as their own times and the copy go.
        micros: rescale(
            rescale(lasts.ticks, timescale, ticks, false),
            ticks,
            MICROS,
            false,
        ),
        pictures: places,
    })
}

/// Writes the clean copy of a converted video, as [`clean_copy`](crate::clean_copy)
/// does for one that was not. The first `source_len` bytes of `input` are the
/// source, and the rest are the pictures of `encoded`.
pub fn clean_copy(
    input: &(impl VideoInput + ?Sized),
    source_len: u64,
    encoded: &Encoded,
    max_duration_secs: u32,
    out: &mut (impl std::io::Write + ?Sized),
) -> Result<VideoDesc, Refusal> {
    let crate::parse::Source {
        timescale,
        mut pictures,
        sound,
    } = read_source(&Front {
        input,
        len: source_len,
    })?;
    cut(&mut pictures, timescale, 0)?;
    let ticks = pictures.played.timescale;
    let lasts = rescale(pictures.edit.lasts, timescale, ticks, false);
    let samples = samples(encoded, source_len, ticks, lasts)?;
    let bytes = samples.last().map_or(source_len, |last| last.source().end);
    if bytes != input.len() {
        return Err(Refusal::Malformed("the pictures do not fill their file"));
    }
    let mut format = read_avcc(&encoded.description, (encoded.width, encoded.height))?;
    format.colour = encoded.colour;
    // 5 and 6 are the same numbers, and 2 leaves the matrix open.
    let same = |code: u32| if code == 5 { 6 } else { code };
    let inside = stated_matrix(&format)?.filter(|code| *code != 2);
    if let (Some(inside), Some(colour)) = (inside, encoded.colour)
        && same(inside) != same(colour.matrix.into())
    {
        return Err(Refusal::Malformed("the encoder states two matrices"));
    }
    let played = Duration::new(lasts, ticks)?;
    let rotation = pictures.codec.rotation;
    let main = Track {
        played,
        media: played,
        others: Vec::new(),
        language: pictures.language,
        edit: Edit {
            start: 0,
            ..pictures.edit
        },
        samples,
        codec: Codec::Picture(Picture { rotation, format }),
    };
    let sound = sound.map(Arc::new);
    let mut movie = Movie {
        timescale,
        main,
        sound,
    };
    crate::write_movie(input, &mut movie, Medium::Video, max_duration_secs, out)?.video()
}

/// Where the pictures of `encoded` lie from `at` on, and their times in ticks of
/// the source, whose own times come back from the microseconds so. The first
/// one stands from the start, and the last one up to the end of `lasts` ticks.
fn samples(encoded: &Encoded, mut at: u64, ticks: u32, lasts: u64) -> Result<Vec<Sample>, Refusal> {
    const TIMES: Refusal = Refusal::Malformed("the pictures do not follow each other");
    // Rounded to the nearest tick, which rounding down alone would miss.
    let nearest = |micros: u64| {
        let twice = rescale(micros.saturating_mul(2), MICROS, ticks, false);
        i64::try_from(twice.saturating_add(1) / 2).unwrap_or(i64::MAX)
    };
    let mut shown: Vec<_> = encoded.pictures.iter().map(|p| nearest(p.micros)).collect();
    if let Some(first) = shown.iter_mut().min() {
        *first = 0;
    }
    // An encoder may put a picture before those shown ahead of it. Then the
    // pictures are decoded at the times at which others are shown.
    let mut times = shown.clone();
    times.sort_unstable();
    let ends = times.iter().skip(1).copied();
    let ends = ends.chain([i64::try_from(lasts).unwrap_or(i64::MAX)]);
    let mut samples = Vec::with_capacity(shown.len());
    for (((picture, shown), time), end) in encoded.pictures.iter().zip(shown).zip(&times).zip(ends)
    {
        let lasts = end.checked_sub(*time).filter(|lasts| *lasts > 0);
        let sample = Sample {
            at,
            source_size: picture.size,
            size: picture.size,
            time: *time,
            ticks: lasts.and_then(|t| u32::try_from(t).ok()).ok_or(TIMES)?,
            shift: i32::try_from(shown.saturating_sub(*time)).map_err(|_| TIMES)?,
            // The filter looks for the key pictures itself.
            sync: false,
        };
        at = sample.source().end;
        samples.push(sample);
    }
    Ok(samples)
}

/// The first bytes of a file, as a file.
struct Front<'a, I: ?Sized> {
    input: &'a I,
    len: u64,
}

impl<I: VideoInput + ?Sized> VideoInput for Front<'_, I> {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), std::io::Error> {
        self.input.read_at(offset, buf)
    }

    fn len(&self) -> u64 {
        self.len
    }
}
