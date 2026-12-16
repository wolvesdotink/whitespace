//! Checks that a zlib stream ends exactly where its data ends.
//!
//! The png crate stops reading a stream once it has the rows it needs and
//! ignores what follows, so a second image could sit behind the first one
//! inside the image data. This inflates the stream once more with
//! miniz_oxide into a ring buffer of 32 KiB, so it costs a second inflate
//! pass but no memory that grows with the image.

use miniz_oxide::inflate::TINFLStatus;
use miniz_oxide::inflate::core::inflate_flags::{
    TINFL_FLAG_COMPUTE_ADLER32, TINFL_FLAG_HAS_MORE_INPUT, TINFL_FLAG_PARSE_ZLIB_HEADER,
};
use miniz_oxide::inflate::core::{DecompressorOxide, decompress};

/// The deflate window, the smallest ring buffer the inflater can use.
const WINDOW: usize = 32 * 1024;

/// Why a stream failed the check.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Error {
    /// The stream does not inflate, or ends before its end code.
    Corrupt,
    /// It inflates to more bytes than the caller allows.
    TooLong,
    /// Bytes follow the end of the stream.
    Trailing,
    /// miniz_oxide reported reading or writing past the buffers it was
    /// given, which its contract rules out: a defect, not a fault of the
    /// stream.
    Defect,
}

/// Inflates the zlib stream made of `parts` in order, and returns the number
/// of bytes it gives. Refuses a stream that gives more than `max_out`
/// bytes, or that ends before the last byte of the last part. Empty parts
/// count for nothing. When `keep` is given, the output is also appended to
/// it. Holds one part at a time, so the parts can be read from the file as
/// the stream needs them.
pub(crate) fn inflate<'a>(
    parts: impl IntoIterator<Item = &'a [u8]>,
    max_out: u64,
    mut keep: Option<&mut Vec<u8>>,
) -> Result<u64, Error> {
    let mut state = Box::new(DecompressorOxide::new());
    let mut ring = vec![0u8; WINDOW];
    let mut at = 0usize;
    let mut produced = 0u64;
    let mut parts = parts.into_iter().filter(|p| !p.is_empty()).peekable();
    while let Some(part) = parts.next() {
        let mut input = part;
        let more = parts.peek().is_some();
        loop {
            let flags = TINFL_FLAG_PARSE_ZLIB_HEADER
                | TINFL_FLAG_COMPUTE_ADLER32
                | if more { TINFL_FLAG_HAS_MORE_INPUT } else { 0 };
            let (status, read, written) = decompress(&mut state, input, &mut ring, at, flags);
            // miniz_oxide reads at most the input and writes at most to the
            // end of the ring, which it treats as circular.
            input = input.get(read..).ok_or(Error::Defect)?;
            let output = ring
                .get(at..at.saturating_add(written))
                .ok_or(Error::Defect)?;
            produced = produced.saturating_add(written as u64);
            if produced > max_out {
                return Err(Error::TooLong);
            }
            if let Some(keep) = keep.as_deref_mut() {
                keep.extend_from_slice(output);
            }
            at = at.saturating_add(written) % WINDOW;
            match status {
                TINFLStatus::Done => {
                    if !input.is_empty() || more {
                        return Err(Error::Trailing);
                    }
                    return Ok(produced);
                }
                TINFLStatus::HasMoreOutput => {}
                TINFLStatus::NeedsMoreInput if input.is_empty() => break,
                _ => return Err(Error::Corrupt),
            }
        }
    }
    Err(Error::Corrupt)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A zlib stream of stored blocks, written by hand so the test needs no
    /// encoder.
    fn deflate(data: &[u8]) -> Vec<u8> {
        let mut out = vec![0x78, 0x01];
        let blocks: Vec<&[u8]> = if data.is_empty() {
            vec![&[]]
        } else {
            data.chunks(65535).collect()
        };
        for (i, block) in blocks.iter().enumerate() {
            out.push(u8::from(i + 1 == blocks.len()));
            let len = block.len() as u16;
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&(!len).to_le_bytes());
            out.extend_from_slice(block);
        }
        let (mut a, mut b) = (1u32, 0u32);
        for &byte in data {
            a = (a + u32::from(byte)) % 65521;
            b = (b + a) % 65521;
        }
        out.extend_from_slice(&((b << 16) | a).to_be_bytes());
        out
    }

    #[test]
    fn exact_streams_pass() {
        let data: Vec<u8> = (0..100_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let stream = deflate(&data);
        assert_eq!(inflate([stream.as_slice()], 100_000, None), Ok(100_000));
        // Split across parts, with empty parts in between and at the end.
        let (a, b) = stream.split_at(1000);
        let mut kept = Vec::new();
        assert_eq!(
            inflate([a, &[], b, &[]], 100_000, Some(&mut kept)),
            Ok(100_000)
        );
        assert_eq!(kept, data);
    }

    #[test]
    fn bad_streams_fail() {
        let stream = deflate(b"hello");
        assert_eq!(inflate([stream.as_slice()], 4, None), Err(Error::TooLong));
        let mut long = stream.clone();
        long.push(0);
        assert_eq!(inflate([long.as_slice()], 5, None), Err(Error::Trailing));
        assert_eq!(
            inflate([stream.as_slice(), b"x"], 5, None),
            Err(Error::Trailing)
        );
        // A second stream after the first.
        assert_eq!(
            inflate([stream.as_slice(), &stream], 10, None),
            Err(Error::Trailing)
        );
        assert_eq!(
            inflate([&stream[..stream.len() - 1]], 5, None),
            Err(Error::Corrupt)
        );
        let mut checksum = stream.clone();
        *checksum.last_mut().unwrap() ^= 1;
        assert_eq!(inflate([checksum.as_slice()], 5, None), Err(Error::Corrupt));
        assert_eq!(inflate([] as [&[u8]; 0], 5, None), Err(Error::Corrupt));
        // A header that names a preset dictionary, with its identifier.
        let mut dictionary = vec![0x78, 0x20, 0, 0, 0, 1];
        dictionary.extend_from_slice(&stream[2..]);
        assert_eq!(
            inflate([dictionary.as_slice()], 5, None),
            Err(Error::Corrupt)
        );
    }
}
