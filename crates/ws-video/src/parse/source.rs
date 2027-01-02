//! A video that a device converts: its tables as in any other file, and the
//! sample entry for a decoder that is not ours. Nothing here is for the hub.

use super::boxes::{Cursor, Noted, only_entry, walk};
use super::track::{self, Codec, Stated, Track, Wants};
use super::{aac, avc, read_movie, read_top};
use crate::error::Refusal;
use crate::{ColourDesc, Rotation, VideoInput};

/// The tracks that a conversion takes from a file.
pub(crate) struct Source {
    /// The unit of the edits.
    pub timescale: u32,
    pub pictures: Track<Foreign>,
    pub sound: Option<Track>,
}

/// What a decoder of the device needs to know of the pictures.
pub(crate) struct Foreign {
    pub rotation: Rotation,
    /// The codec as RFC 6381 writes it.
    pub codec: String,
    /// The body of `hvcC` or `avcC`.
    pub description: Vec<u8>,
    /// The size a player shows before it turns the picture.
    pub width: u32,
    pub height: u32,
    /// Whether a pixel has more than 8 bits for a colour.
    pub deep: bool,
    pub colour: Option<ColourDesc>,
}

/// Reads the one video track of `input`, in H.264 or HEVC, and its first track
/// of sound. An iPhone writes the same sound a second time, in a format of its
/// own, and players take the first.
pub(crate) fn read_source(input: &(impl VideoInput + ?Sized)) -> Result<Source, Refusal> {
    let mut top = read_top(input)?;
    let noted = &mut top.noted;
    let (movie, traks) = read_movie(&top.moov, noted)?;
    let (mut pictures, mut sound) = (None, None);
    for trak in traks {
        let wants = Wants {
            video: pictures.is_none(),
            audio: sound.is_none(),
        };
        match track::open(trak, movie.timescale, &top.mdat, wants, noted)? {
            (handler, Some(track)) if handler == *b"vide" => {
                pictures = Some(track.with(|stated| read_entry(&stated, noted))?);
            }
            (_, Some(track)) => {
                let read = |stated: Stated<'_>| aac::read_stsd(stated.stsd, noted);
                sound = Some(track.with(read)?.with(|sound| Ok(Codec::Sound(sound)))?);
            }
            (handler, None) if handler == *b"vide" => return Err(Refusal::MultipleVideoTracks),
            (_, None) => {}
        }
    }
    Ok(Source {
        timescale: movie.timescale,
        pictures: pictures.ok_or(Refusal::NoVideoTrack)?,
        sound,
    })
}

fn read_entry(stated: &Stated<'_>, noted: &mut Noted) -> Result<Foreign, Refusal> {
    let (kind, entry) = only_entry(stated.stsd)?;
    let mut c = Cursor(entry);
    c.bytes(24)?; // reserved, data reference index, QuickTime fields
    let (width, height) = (c.u16()?.into(), c.u16()?.into());
    c.bytes(50)?; // resolution, frame count, compressor name, depth
    let config = match &kind {
        b"avc1" => b"avcC",
        b"hvc1" | b"hev1" => b"hvcC",
        _ => return Err(Refusal::UnsupportedCodec),
    };
    let ([description], [colr, pasp]) = walk(c.0, [config], [b"colr", b"pasp"], noted)?;
    let (codec, deep) = if kind == *b"avc1" {
        // The same rules as for a copy: a browser decodes half pictures or 10
        // bits in H.264 into something, and does not say what.
        let [profile, flags, level] = avc::read_stsd(stated.stsd, noted)?.stated;
        (format!("avc1.{profile:02x}{flags:02x}{level:02x}"), false)
    } else {
        read_hvcc(&String::from_utf8_lossy(&kind), description)?
    };
    let spacing = pasp.map(|pasp| avc::read_pasp(pasp, width)).transpose()?;
    let stretched = spacing.flatten().and_then(|[across, down]| {
        let shown = u64::from(width).saturating_mul(across.into());
        u32::try_from(shown.checked_div(down.into())?).ok()
    });
    if width == 0 || height == 0 {
        return Err(Refusal::Malformed("a picture without a side"));
    }
    Ok(Foreign {
        rotation: stated.rotation,
        codec,
        description: description.to_vec(),
        width: stretched.unwrap_or(width),
        height,
        deep,
        // The decoder reads a profile of colours in the pictures themselves.
        colour: colr.and_then(|colr| avc::read_colr(colr).ok()),
    })
}

/// The codec string of an `hvcC` (ISO/IEC 14496-15, annex E), and whether the
/// pictures have more than 8 bits.
fn read_hvcc(kind: &str, body: &[u8]) -> Result<(String, bool), Refusal> {
    let mut c = Cursor(body);
    if c.u8()? != 1 {
        return Err(Refusal::Malformed("unknown hvcC version"));
    }
    let profile = c.u8()?;
    let fits = c.u32()?.reverse_bits();
    let flags: [u8; 6] = c.array()?;
    let level = c.u8()?;
    c.bytes(4)?; // segmentation, parallelism, chroma format
    let deep = c.u8()? & 7 > 0;
    // Progressive is the first flag, and interlaced the second.
    if flags.first().is_some_and(|first| first & 0xC0 == 0x40) {
        return Err(Refusal::UnsupportedProfile("interlaced"));
    }
    let space = ["", "A", "B", "C"];
    let space = space.get(usize::from(profile >> 6)).unwrap_or(&"");
    let tier = if profile & 0x20 == 0 { 'L' } else { 'H' };
    let number = profile & 0x1F;
    let mut codec = format!("{kind}.{space}{number}.{fits:X}.{tier}{level}");
    let used = flags.iter().rposition(|flag| *flag != 0);
    for flag in flags
        .iter()
        .take(used.map_or(0, |last| last.saturating_add(1)))
    {
        codec.push_str(&format!(".{flag:X}"));
    }
    Ok((codec, deep))
}
