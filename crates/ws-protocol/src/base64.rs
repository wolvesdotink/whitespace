//! Base64url without padding, as in RFC 4648 section 5, for the request
//! signature header.
//!
//! Decoding is strict, so that each byte string has exactly one text form:
//! only the 64 characters of the URL-safe alphabet, no padding, no
//! whitespace, no length that leaves a single character over, and the bits
//! that the last character carries beyond the data must be zero.

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

pub(crate) fn encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3).saturating_mul(4));
    for chunk in groups::<3>(bytes) {
        // The bytes a short last chunk lacks are zero bits.
        let byte = |i: usize| u32::from(chunk.get(i).copied().unwrap_or(0));
        let n = (byte(0) << 16) | (byte(1) << 8) | byte(2);
        // A chunk of k bytes gives k + 1 characters. Every shift in SHIFTS
        // is below 32, so wrapping_shr shifts by exactly that much.
        for shift in SHIFTS.into_iter().take(chunk.len().saturating_add(1)) {
            out.push(symbol(n.wrapping_shr(shift)));
        }
    }
    out
}

/// The character for the low 6 bits of `bits`.
fn symbol(bits: u32) -> char {
    let [low, ..] = bits.to_le_bytes();
    #[cfg_attr(
        not(test),
        expect(
            clippy::indexing_slicing,
            reason = "index masked to 6 bits; ALPHABET has 64 entries"
        )
    )]
    let c = ALPHABET[usize::from(low & 0x3f)];
    char::from(c)
}

/// The groups of `N` items of `items`, then the shorter rest if there is
/// one: `chunks(N)` without a size that could be 0.
fn groups<const N: usize>(items: &[u8]) -> impl Iterator<Item = &[u8]> {
    let (full, rest) = items.as_chunks::<N>();
    full.iter()
        .map(<[u8; N]>::as_slice)
        .chain((!rest.is_empty()).then_some(rest))
}

/// Where each character of a group of four sits in the 24 bits it encodes.
const SHIFTS: [u32; 4] = [18, 12, 6, 0];

fn value(c: u8) -> Option<u32> {
    let v = match c {
        b'A'..=b'Z' => c.checked_sub(b'A')?,
        b'a'..=b'z' => c.checked_sub(b'a')?.checked_add(26)?,
        b'0'..=b'9' => c.checked_sub(b'0')?.checked_add(52)?,
        b'-' => 62,
        b'_' => 63,
        _ => return None,
    };
    Some(u32::from(v))
}

/// `None` for any text that [`encode`] does not produce.
pub(crate) fn decode(text: &str) -> Option<Vec<u8>> {
    let text = text.as_bytes();
    if text.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity((text.len() / 4).saturating_mul(3).saturating_add(2));
    for chunk in groups::<4>(text) {
        let mut n = 0u32;
        for (shift, &c) in SHIFTS.into_iter().zip(chunk) {
            n |= value(c)?.checked_shl(shift)?;
        }
        let bytes = n.to_be_bytes();
        // A chunk of k characters carries k - 1 bytes.
        let len = chunk.len().checked_sub(1)?;
        // The low bits of the last character that carry no data must be 0.
        let carried = u32::try_from(len).ok()?.checked_mul(8)?.checked_add(8)?;
        let unused = u32::MAX.checked_shr(carried).unwrap_or(0);
        if n & unused != 0 {
            return None;
        }
        out.extend_from_slice(bytes.get(1..=len)?);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc_4648_vectors() {
        // RFC 4648 section 10, without padding. These inputs have the same
        // encoding in the standard and the URL-safe alphabet.
        let cases: [(&[u8], &str); 7] = [
            (b"", ""),
            (b"f", "Zg"),
            (b"fo", "Zm8"),
            (b"foo", "Zm9v"),
            (b"foob", "Zm9vYg"),
            (b"fooba", "Zm9vYmE"),
            (b"foobar", "Zm9vYmFy"),
        ];
        for (bytes, text) in cases {
            assert_eq!(encode(bytes), text);
            assert_eq!(decode(text).as_deref(), Some(bytes));
        }
    }

    #[test]
    fn each_6_bit_value_has_its_character() {
        let symbols: String = (0..64).map(symbol).collect();
        assert_eq!(symbols.as_bytes(), ALPHABET);
        // Only the low 6 bits count.
        assert_eq!(symbol(64 + 5), 'F');
    }

    #[test]
    fn url_safe_alphabet() {
        assert_eq!(encode(&[0xfb, 0xff]), "-_8");
        assert_eq!(decode("-_8"), Some(vec![0xfb, 0xff]));
        assert_eq!(decode("+/8"), None);
    }

    #[test]
    fn rejects_non_canonical_text() {
        // Padding, whitespace, a lone final character.
        assert_eq!(decode("Zg=="), None);
        assert_eq!(decode("Zm9v "), None);
        assert_eq!(decode("Zm9vY"), None);
        // A lone "A" has no bits set, so only the length refuses it.
        assert_eq!(decode("Zm9vA"), None);
        assert_eq!(decode("A"), None);
        // "Zh" decodes to the same byte as "Zg" if the unused bits are
        // ignored.
        assert_eq!(decode("Zh"), None);
        assert_eq!(decode("Zm9"), None);
        assert_eq!(decode("Zm8"), Some(b"fo".to_vec()));
        assert_eq!(decode("é"), None);
    }

    #[test]
    fn round_trips_every_length() {
        for len in 0..300 {
            let bytes: Vec<u8> = (0..len).map(|i| (i * 7 + 3) as u8).collect();
            assert_eq!(decode(&encode(&bytes)), Some(bytes));
        }
    }
}
