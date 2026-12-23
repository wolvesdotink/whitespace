//! The audio codec: `mp4a`, `esds` and the AudioSpecificConfig.

use super::boxes::{Cursor, Noted, only_entry, walk};
use crate::AudioInfo;
use crate::error::Refusal;

/// How a player decodes the audio track.
#[derive(Clone)]
pub(crate) struct Sound {
    pub info: AudioInfo,
    /// The AudioSpecificConfig, of which [`read_config`] judges every bit.
    pub config: Vec<u8>,
}

/// Reads the audio `stsd`. The parameters come from the AudioSpecificConfig,
/// which players decode by, and `mp4a` may state no others.
pub(crate) fn read_stsd(body: &[u8], noted: &mut Noted) -> Result<Sound, Refusal> {
    let (kind, entry) = only_entry(body)?;
    if kind != *b"mp4a" {
        return Err(Refusal::UnsupportedAudio("not mp4a"));
    }
    let mut c = Cursor(entry);
    c.bytes(8)?; // reserved, data reference index
    let version = c.u16()?;
    c.bytes(6)?; // revision, vendor
    let channels = c.u16()?;
    c.bytes(6)?; // sample size, compression id, packet size
    let sample_rate = c.u32()? >> 16;
    match version {
        0 => {}
        1 => {
            c.bytes(16)?; // the four QuickTime fields of version 1
        }
        _ => return Err(Refusal::UnsupportedAudio("mp4a version above 1")),
    }

    let esds = match walk(c.0, [], [b"esds", b"wave"], noted)? {
        ([], [Some(esds), None]) => esds,
        ([], [None, Some(wave)]) => {
            let ([esds], []) = walk(wave, [b"esds"], [], noted)?;
            esds
        }
        _ => return Err(Refusal::Malformed("not exactly one of esds and wave")),
    };
    let config = read_esds(esds)?;
    let audio = read_config(config)?;
    // The 16 bits of `mp4a` cannot hold 88,200 and 96,000 Hz.
    let fits = audio.sample_rate <= u16::MAX.into();
    if fits && sample_rate != 0 && sample_rate != audio.sample_rate
        || channels != 0 && channels != audio.channels.into()
    {
        return Err(Refusal::Malformed(
            "mp4a disagrees with the AudioSpecificConfig",
        ));
    }
    Ok(Sound {
        info: audio,
        config: config.to_vec(),
    })
}

/// Reads `esds`: one ES descriptor without dependence, URL or clock
/// reference, that holds a decoder config with one AudioSpecificConfig and
/// the predefined sync layer config, and nothing else at any level. Returns
/// the AudioSpecificConfig.
fn read_esds(body: &[u8]) -> Result<&[u8], Refusal> {
    let mut c = Cursor(body);
    c.version(0)?;
    let mut stream = descriptor(&mut c, 3)?;
    c.finish()?;
    let [_, _, flags] = stream.array()?;
    if flags & 0xE0 != 0 {
        return Err(Refusal::UnsupportedAudio("ES descriptor flags"));
    }
    let mut decoder = descriptor(&mut stream, 4)?;
    if descriptor(&mut stream, 6)?.0 != [2] {
        return Err(Refusal::Malformed("sync layer config is not predefined"));
    }
    stream.finish()?;
    if decoder.u8()? != 0x40 {
        return Err(Refusal::UnsupportedAudio("object type is not MPEG-4 audio"));
    }
    decoder.bytes(12)?; // stream type, buffer size, bitrates
    let config = descriptor(&mut decoder, 5)?;
    decoder.finish()?;
    Ok(config.0)
}

/// The body of the next descriptor, which must have this tag. Its length is
/// at most four bytes of seven bits, the last without the high bit.
fn descriptor<'a>(c: &mut Cursor<'a>, tag: u8) -> Result<Cursor<'a>, Refusal> {
    if c.u8()? != tag {
        return Err(Refusal::Malformed("unexpected descriptor in esds"));
    }
    let mut len = 0usize;
    for _ in 0..4 {
        let byte = c.u8()?;
        len = len << 7 | usize::from(byte & 0x7F);
        if byte & 0x80 == 0 {
            return c.bytes(len).map(Cursor);
        }
    }
    Err(Refusal::Malformed("descriptor length above four bytes"))
}

/// Reads an AudioSpecificConfig of exactly one shape: AAC-LC, a rate from the
/// table, one or two channels, the three GASpecificConfig bits zero. Encoders
/// of plain AAC-LC may append that there is no SBR (`0x2B7`, type 5, flag 0).
fn read_config(config: &[u8]) -> Result<AudioInfo, Refusal> {
    const RATES: [u32; 13] = [
        96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
    ];
    let ([high, low] | [high, low, 0x56, 0xE5, 0x00]) = config else {
        return Err(Refusal::UnsupportedAudio("AudioSpecificConfig extension"));
    };
    let bits = u16::from_be_bytes([*high, *low]);
    if bits >> 11 != 2 {
        return Err(Refusal::UnsupportedAudio("not AAC-LC"));
    }
    let sample_rate = *RATES
        .get(usize::from(bits >> 7 & 0xF))
        .ok_or(Refusal::UnsupportedAudio("sample rate not in the table"))?;
    let channels = match bits >> 3 & 0xF {
        1 => 1,
        2 => 2,
        _ => return Err(Refusal::UnsupportedAudio("not mono or stereo")),
    };
    if bits & 7 != 0 {
        return Err(Refusal::UnsupportedAudio("GASpecificConfig bits"));
    }
    Ok(AudioInfo {
        sample_rate,
        channels,
    })
}
