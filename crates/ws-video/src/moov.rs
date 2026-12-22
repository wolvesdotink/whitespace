//! The bytes of a clean copy before its samples: `ftyp`, `moov` and the
//! header of `mdat`. The initialisation segment holds the same `moov`, without
//! what it says of the samples.
//!
//! Every field is a constant or follows from what the parser read. A size or
//! a time that 32 bits cannot hold is a refusal.

use crate::copy::Chunk;
use crate::error::{Limit, Refusal};
use crate::parse::{Codec, Format, Kind, Movie, Picture, Sample, Sound, Track};
use crate::{H264Profile, Rotation};

/// 1 as a 16.16 fixed-point number.
const ONE: u32 = 0x0001_0000;

/// The brand and its version, then the brands the file fits: ISO base media,
/// H.264 in it, MP4 with `esds`.
const FTYP: &[u8] = b"isom\0\0\0\0isomavc1mp42";

/// The same for the initialisation segment: the sixth edition of ISO base
/// media, whose fragments state their time and count offsets from themselves.
const FTYP_FRAGMENTS: &[u8] = b"iso6\0\0\0\0iso6avc1mp42";

/// The language code `und`.
const UNDETERMINED: u16 = 0x55C4;

/// What the boxes of a track say that differs between video and audio.
struct Look {
    number: u32,
    handler: Kind,
    /// `vmhd` or `smhd`.
    header: Vec<u8>,
    /// The volume as an 8.8 fixed-point number, then two reserved bytes.
    volume: u32,
    matrix: [u32; 9],
    /// Width and height as 16.16 fixed-point numbers.
    size: [u32; 2],
    /// `avc1` or `mp4a`.
    entry: Vec<u8>,
}

/// Where the samples lie: their chunks, and where the first one starts.
type Places<'a> = (&'a [Chunk<'a>], u64);

/// Every byte before the samples, of which the first will lie at `start` and
/// which have `payload` bytes together.
pub(crate) fn head(
    movie: &Movie,
    chunks: &[Chunk<'_>],
    start: u64,
    payload: u64,
) -> Result<Vec<u8>, Refusal> {
    let mdat = u32::try_from(payload.saturating_add(8)).map_err(|_| FILE_SIZE)?;
    let boxes = [
        &boxed(b"ftyp", &[FTYP])?[..],
        &moov(movie, Some((chunks, start)))?,
        &mdat.to_be_bytes(),
        b"mdat",
    ];
    Ok(boxes.concat())
}

/// The initialisation segment: the tracks without samples, durations and
/// edits. The segments state their times so that no edit is needed.
pub(crate) fn initialisation(movie: &Movie, original: &[u8; 33]) -> Result<Vec<u8>, Refusal> {
    let ftyp = boxed(b"ftyp", &[FTYP_FRAGMENTS])?;
    Ok([ftyp, owner(original)?, moov(movie, None)?].concat())
}

/// The box that ties a segment to the one original it was made of. Every
/// reader of ISO base media passes over `free`, whatever it holds.
pub(crate) fn owner(original: &[u8; 33]) -> Result<Vec<u8>, Refusal> {
    boxed(b"free", &[original])
}

fn moov(movie: &Movie, places: Option<Places<'_>>) -> Result<Vec<u8>, Refusal> {
    let (mut traks, mut longest, mut next_track) = (Vec::new(), 0, 1);
    for track in movie.tracks() {
        traks.extend(trak(track, &look(next_track, &track.codec)?, places)?);
        longest = longest.max(duration(track)?);
        next_track = next_track.saturating_add(1);
    }
    let mut mvex = Vec::new();
    if places.is_none() {
        longest = 0;
        for number in 1..next_track {
            // Sample entry 1; every fragment states the rest itself.
            mvex.extend(leaf(b"trex", &[0, number, 1, 0, 0, 0])?);
        }
        mvex = boxed(b"mvex", &[&mvex])?;
    }
    let mvhd = [
        &[0, 0, 0, movie.timescale, longest][..], // version, created, modified
        &[ONE, 0x0100_0000, 0, 0],                // rate, volume, reserved
        &matrix(Rotation::None, [0, 0]),
        &[0, 0, 0, 0, 0, 0, next_track], // predefined
    ];
    let mvhd = leaf(b"mvhd", &mvhd.concat())?;
    boxed(b"moov", &[&mvhd, &traks, &mvex])
}

fn look(number: u32, codec: &Codec) -> Result<Look, Refusal> {
    Ok(match codec {
        Codec::Picture(picture) => {
            let size = track_size(&picture.format);
            Look {
                number,
                handler: *b"vide",
                header: leaf(b"vmhd", &[1, 0, 0])?,
                volume: 0,
                matrix: matrix(picture.rotation, size),
                size,
                entry: avc1(&picture.format)?,
            }
        }
        Codec::Sound(sound) => Look {
            number,
            handler: *b"soun",
            header: leaf(b"smhd", &[0, 0])?,
            volume: 0x0100_0000,
            matrix: matrix(Rotation::None, [0, 0]),
            size: [0, 0],
            entry: mp4a(sound)?,
        },
    })
}

fn trak(track: &Track, look: &Look, places: Option<Places<'_>>) -> Result<Vec<u8>, Refusal> {
    let (samples, lasts) = match places {
        Some(_) => (&track.samples[..], duration(track)?),
        None => (&[][..], 0),
    };
    let tkhd = [
        &[3, 0, 0, look.number, 0, lasts][..], // enabled, in the movie
        &[0, 0, 0, look.volume],               // reserved, layer, group
        &look.matrix,
        &look.size,
    ];
    let mut edts = Vec::new();
    if places.is_some() {
        edts = boxed(b"edts", &[&elst(track)?])?;
    }

    let media = samples.last().map_or(0, Sample::end);
    let mdhd = [
        &[0, 0, 0, track.played.timescale][..],
        &[ticks(media.unsigned_abs())?],
        &[u32::from(language(track.language)) << 16],
    ];
    // Twelve reserved bytes, then the zero that ends an empty name.
    let hdlr = boxed(b"hdlr", &[&[0; 8], &look.handler, &[0; 13]])?;
    let url = leaf(b"url ", &[1])?;
    let dref = boxed(b"dref", &[&words(&[0, 1]), &url])?;
    let dinf = boxed(b"dinf", &[&dref])?;
    let stbl = stbl(samples, look, places.unwrap_or_default())?;
    let minf = boxed(b"minf", &[&look.header, &dinf, &stbl])?;
    let mdia = boxed(b"mdia", &[&leaf(b"mdhd", &mdhd.concat())?, &hdlr, &minf])?;
    boxed(b"trak", &[&leaf(b"tkhd", &tkhd.concat())?, &edts, &mdia])
}

fn elst(track: &Track) -> Result<Vec<u8>, Refusal> {
    let mut edits = Vec::new();
    if track.edit.wait > 0 {
        edits.push([ticks(track.edit.wait)?, u32::MAX, ONE]);
    }
    edits.push([ticks(track.edit.lasts)?, track.edit.start, ONE]);
    table(b"elst", &edits)
}

fn stbl(samples: &[Sample], look: &Look, (chunks, start): Places<'_>) -> Result<Vec<u8>, Refusal> {
    let stsd = boxed(b"stsd", &[&words(&[0, 1]), &look.entry])?;
    let stts = table(b"stts", &runs(samples.iter().map(|s| s.ticks)))?;
    let shifts = runs(samples.iter().map(|s| s.shift.unsigned_abs()));
    let ctts = match shifts.as_slice() {
        [] | [[_, 0]] => Vec::new(),
        rows => table(b"ctts", rows)?,
    };
    let syncs: Vec<_> = (1..)
        .zip(samples)
        .filter(|(_, sample)| sample.sync)
        .map(|(number, _)| [number])
        .collect();
    let stss = if look.handler == *b"vide" && !samples.is_empty() {
        table(b"stss", &syncs)?
    } else {
        Vec::new()
    };

    let mut runs = Vec::<[u32; 3]>::new();
    let mut offsets = Vec::new();
    let ours = chunks.iter().filter(|chunk| chunk.track == look.number);
    for (number, chunk) in (1..).zip(ours) {
        let count = u32::try_from(chunk.samples.len()).map_err(|_| MOOV_SIZE)?;
        if runs.last().is_none_or(|[_, last, _]| *last != count) {
            runs.push([number, count, 1]);
        }
        let offset = u32::try_from(start.saturating_add(chunk.offset));
        offsets.push([offset.map_err(|_| FILE_SIZE)?]);
    }
    let stsc = table(b"stsc", &runs)?;
    let sizes: Vec<_> = samples.iter().map(|s| s.size).collect();
    let count = u32::try_from(sizes.len()).map_err(|_| MOOV_SIZE)?;
    let stsz = boxed(b"stsz", &[&words(&[0, 0, count]), &words(&sizes)])?;
    let stco = table(b"stco", &offsets)?;
    boxed(b"stbl", &[&stsd, &stts, &ctts, &stss, &stsc, &stsz, &stco])
}

fn avc1(format: &Format) -> Result<Vec<u8>, Refusal> {
    let [profile, flags, level] = format.stated;
    let mut avcc = vec![1, profile, flags, level, 0xFC | format.length_size];
    for (sets, reserved) in [(&format.sequence_sets, 0xE0), (&format.picture_sets, 0)] {
        avcc.push(reserved | u8::try_from(sets.len()).map_err(|_| MOOV_SIZE)?);
        for set in sets {
            let len = u16::try_from(set.len()).map_err(|_| MOOV_SIZE)?;
            avcc.extend(len.to_be_bytes());
            avcc.extend(set);
        }
    }
    if format.profile == H264Profile::High {
        // 4:2:0, 8 bits, 8 bits, no extensions; the bits before are reserved.
        avcc.extend([0xFD, 0xF8, 0xF8, 0]);
    }
    let colr = match &format.colour {
        None => Vec::new(),
        Some(colour) => {
            let kind = colour.full_range.map_or(b"nclc", |_| b"nclx");
            let codes = [colour.primaries, colour.transfer, colour.matrix];
            let codes = codes.map(u16::to_be_bytes);
            let range = colour.full_range.map(|full| [u8::from(full) << 7]);
            boxed(
                b"colr",
                &[kind, codes.as_flattened(), range.as_slice().as_flattened()],
            )?
        }
    };
    let pasp = match &format.spacing {
        None => Vec::new(),
        Some(spacing) => leaf(b"pasp", spacing)?,
    };
    let fields = [
        &[0, 1, 0, 0, 0, 0][..], // data reference 1, predefined, reserved
        &[format.width << 16 | format.height],
        &[72 * ONE, 72 * ONE, 0],        // resolution, reserved
        &[ONE, 0, 0, 0, 0, 0, 0, 0, 24], // one frame a sample, empty name, depth
    ];
    let fields = [&words(&fields.concat())[..], &[0xFF, 0xFF]].concat(); // predefined
    let avcc = boxed(b"avcC", &[&avcc])?;
    boxed(b"avc1", &[&fields, &avcc, &colr, &pasp])
}

fn mp4a(sound: &Sound) -> Result<Vec<u8>, Refusal> {
    let descriptor = |tag: u8, body: &[u8]| {
        // The longest body has 32 bytes, and one byte of length holds 127.
        let len = u8::try_from(body.len()).map_err(|_| MOOV_SIZE)?;
        Ok::<_, Refusal>([&[tag, len], body].concat())
    };
    // MPEG-4 audio in an audio stream; buffer size and bitrates not stated.
    let decoder = [&[0x40, 0x15][..], &[0; 11], &descriptor(5, &sound.config)?];
    // No stream id, no flags; the sync layer config MP4 predefines.
    let stream = [
        &[0, 0, 0][..],
        &descriptor(4, &decoder.concat())?,
        &[6, 1, 2],
    ];
    let esds = boxed(b"esds", &[&[0; 4], &descriptor(3, &stream.concat())?])?;
    // The 16 bits cannot hold 88,200 and 96,000 Hz; 0 says so.
    let rate = u16::try_from(sound.info.sample_rate).unwrap_or(0);
    let fields = words(&[
        0,
        1, // data reference
        0,
        0,
        u32::from(sound.info.channels) << 16 | 16, // bits a sample
        0,
        u32::from(rate) << 16,
    ]);
    boxed(b"mp4a", &[&fields, &esds])
}

/// The size a player shows the track at before it turns it. Only `pasp`
/// stretches it: the reader does not look at what `tkhd` states.
fn track_size(format: &Format) -> [u32; 2] {
    let [width, height] = [format.width, format.height].map(|side| side << 16);
    let stretched = format.spacing.and_then(|[across, down]| {
        let width = u64::from(width).saturating_mul(across.into());
        let width = u32::try_from(width.checked_div(down.into())?).ok();
        width.filter(|width| *width > 0)
    });
    [stretched.unwrap_or(width), height]
}

/// The width and height in pixels a player shows the picture at: stretched,
/// then turned.
pub(crate) fn shown_size(picture: &Picture) -> (u32, u32) {
    let [width, height] = track_size(&picture.format).map(|side| (side >> 16).max(1));
    match picture.rotation {
        Rotation::None | Rotation::Cw180 => (width, height),
        Rotation::Cw90 | Rotation::Cw270 => (height, width),
    }
}

/// Turns the picture, then moves it back to where both coordinates start.
fn matrix(rotation: Rotation, [width, height]: [u32; 2]) -> [u32; 9] {
    const NEG: u32 = ONE.wrapping_neg();
    const LAST: u32 = 0x4000_0000;
    match rotation {
        Rotation::None => [ONE, 0, 0, 0, ONE, 0, 0, 0, LAST],
        Rotation::Cw90 => [0, ONE, 0, NEG, 0, 0, height, 0, LAST],
        Rotation::Cw180 => [NEG, 0, 0, 0, NEG, 0, width, height, LAST],
        Rotation::Cw270 => [0, NEG, 0, ONE, 0, 0, 0, width, LAST],
    }
}

/// The code if it is three letters, 5 bits each, or that of no language:
/// QuickTime files hold numbers of another list.
fn language(code: u16) -> u16 {
    let letters = [code >> 10, code >> 5 & 0x1F, code & 0x1F];
    if letters.iter().all(|letter| (1..=26).contains(letter)) {
        code
    } else {
        UNDETERMINED
    }
}

/// How long the track plays with its wait, in ticks of the movie.
fn duration(track: &Track) -> Result<u32, Refusal> {
    ticks(track.edit.wait.saturating_add(track.edit.lasts))
}

const FILE_SIZE: Refusal = Refusal::OverLimit(Limit::FileSize);
const MOOV_SIZE: Refusal = Refusal::OverLimit(Limit::MoovSize);

/// A time in the 32 bits of version 0, which every player reads.
fn ticks(ticks: u64) -> Result<u32, Refusal> {
    u32::try_from(ticks).map_err(|_| Refusal::OverLimit(Limit::Duration))
}

/// How often each value follows itself, for `stts` and `ctts`.
fn runs(values: impl Iterator<Item = u32>) -> Vec<[u32; 2]> {
    let mut runs = Vec::<[u32; 2]>::new();
    for value in values {
        match runs.last_mut() {
            Some([count, last]) if *last == value => *count = count.saturating_add(1),
            _ => runs.push([1, value]),
        }
    }
    runs
}

pub(crate) fn words(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_be_bytes()).collect()
}

/// A table of version 0: the number of rows, then the rows.
fn table<const N: usize>(kind: &Kind, rows: &[[u32; N]]) -> Result<Vec<u8>, Refusal> {
    let count = u32::try_from(rows.len()).map_err(|_| MOOV_SIZE)?;
    boxed(kind, &[&words(&[0, count]), &words(rows.as_flattened())])
}

pub(crate) fn leaf(kind: &Kind, fields: &[u32]) -> Result<Vec<u8>, Refusal> {
    boxed(kind, &[&words(fields)])
}

pub(crate) fn boxed(kind: &Kind, parts: &[&[u8]]) -> Result<Vec<u8>, Refusal> {
    let body = parts.concat();
    let size = u32::try_from(body.len().saturating_add(8)).map_err(|_| MOOV_SIZE)?;
    Ok([&size.to_be_bytes(), &kind[..], &body].concat())
}
