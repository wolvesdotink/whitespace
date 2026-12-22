//! The two playlists, with tags of storage section 9.3 only.
//!
//! No playlist comes near its limit of 1 MiB: a segment takes at most 100
//! bytes, and there are at most 2,045.

use crate::Rotation;
use crate::moov::track_size;
use crate::parse::{Codec, Movie};
use crate::segments::{Cut, Segment};

/// Every playlist starts with these. `EXT-X-MAP` needs version 6.
const START: [&str; 3] = ["#EXTM3U", "#EXT-X-VERSION:6", "#EXT-X-INDEPENDENT-SEGMENTS"];

/// Whole seconds, rounded to the nearest, as a target duration counts them.
pub(crate) fn seconds(micros: u64) -> u64 {
    micros.saturating_add(500_000) / 1_000_000
}

/// The media playlist of these segments, in the order of `ids`.
pub(crate) fn media(cut: &Cut, initialisation: &[u8; 33], ids: &[[u8; 33]]) -> String {
    let mut lines = START.map(String::from).to_vec();
    lines.push(format!("#EXT-X-TARGETDURATION:{}", target(cut)));
    lines.push("#EXT-X-PLAYLIST-TYPE:VOD".into());
    if cut.skipped_micros > 0 {
        let offset = decimal(cut.skipped_micros);
        lines.push(format!("#EXT-X-START:TIME-OFFSET={offset},PRECISE=YES"));
    }
    lines.push(format!("#EXT-X-MAP:URI=\"{}\"", text(initialisation)));
    for (segment, id) in cut.segments.iter().zip(ids) {
        lines.push(format!("#EXTINF:{},", decimal(segment.micros)));
        lines.push(text(id));
    }
    lines.push("#EXT-X-ENDLIST\n".into());
    lines.join("\n")
}

/// The multivariant playlist with the one rendition there is.
pub(crate) fn multivariant(movie: &Movie, cut: &Cut, media: &[u8; 33]) -> String {
    let rendition = match &movie.main.codec {
        Codec::Picture(picture) => {
            let [profile, flags, level] = picture.format.stated;
            let sound = movie.sound.as_ref().map_or("", |_| ",mp4a.40.2");
            // As it is shown: stretched, then turned.
            let [width, height] = track_size(&picture.format).map(|side| (side >> 16).max(1));
            let (width, height) = match picture.rotation {
                Rotation::None | Rotation::Cw180 => (width, height),
                Rotation::Cw90 | Rotation::Cw270 => (height, width),
            };
            format!(
                "CODECS=\"avc1.{profile:02x}{flags:02x}{level:02x}{sound}\",\
                 RESOLUTION={width}x{height},CLOSED-CAPTIONS=NONE"
            )
        }
        Codec::Sound(_) => "CODECS=\"mp4a.40.2\"".into(),
    };
    let average = rate(cut.segments.iter().fold((0, 0), add));
    let peak = peak(&cut.segments, target(cut)).max(average);
    let mut lines = START.map(String::from).to_vec();
    lines.push(format!(
        "#EXT-X-STREAM-INF:BANDWIDTH={peak},AVERAGE-BANDWIDTH={average},{rendition}"
    ));
    lines.push(text(media));
    lines.push(String::new());
    lines.join("\n")
}

/// The longest segment in whole seconds, at least 1.
fn target(cut: &Cut) -> u64 {
    let seconds = cut.segments.iter().map(|segment| seconds(segment.micros));
    seconds.max().unwrap_or(0).max(1)
}

/// The highest bit rate of segments in a row that last between half and one
/// and a half target durations together, as RFC 8216 defines the peak. 0 if
/// none do, as in a video of one short segment. A short segment beside a long
/// one can be in no such row, so the average can be above the peak.
fn peak(segments: &[Segment], target: u64) -> u64 {
    let half = target.saturating_mul(500_000);
    let mut peak = 0;
    for start in 0..segments.len() {
        let mut row = (0, 0);
        for segment in segments.iter().skip(start) {
            row = add(row, segment);
            if row.1 > half.saturating_mul(3) {
                break;
            }
            if row.1 >= half {
                peak = peak.max(rate(row));
            }
        }
    }
    peak
}

/// Bytes and microseconds of segments in a row, with one more.
fn add((bytes, micros): (u64, u64), segment: &Segment) -> (u64, u64) {
    (
        bytes.saturating_add(segment.bytes()),
        micros.saturating_add(segment.micros),
    )
}

/// Bits a second, rounded up.
fn rate((bytes, micros): (u64, u64)) -> u64 {
    let bits = bytes.saturating_mul(8);
    bits.saturating_mul(1_000_000).div_ceil(micros.max(1))
}

fn decimal(micros: u64) -> String {
    format!("{}.{:06}", micros / 1_000_000, micros % 1_000_000)
}

/// The text form of a content id (storage section 5.1).
fn text(id: &[u8; 33]) -> String {
    id.iter().map(|byte| format!("{byte:02x}")).collect()
}
