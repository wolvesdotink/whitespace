//! The `Range` header of section 8.2 of the binding.

use ws_storage::RangeRequest;

/// The range a `Range` header asks for, or `None` if the provider answers
/// as if the header were absent: a header it cannot parse, a unit other
/// than bytes, or more than one range (section 8.2). Suffix ranges are
/// supported, so `bytes=-0` is a request that
/// [`RangeRequest::resolve`] refuses as not satisfiable.
pub fn parse_range(value: &[u8]) -> Option<RangeRequest> {
    let value = std::str::from_utf8(value).ok()?;
    let spec = value.trim_matches(|c| c == ' ' || c == '\t');
    let (unit, set) = spec.split_once('=')?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    // One range only: a list, even with empty elements, is answered whole.
    if set.contains(',') {
        return None;
    }
    let (first, last) = set.split_once('-')?;
    let first = first.trim_matches(|c| c == ' ' || c == '\t');
    let last = last.trim_matches(|c| c == ' ' || c == '\t');
    match (first.is_empty(), last.is_empty()) {
        (true, true) => None,
        (true, false) => Some(RangeRequest::Suffix(number(last)?)),
        (false, true) => Some(RangeRequest::From(number(first)?)),
        (false, false) => {
            let (first, last) = (number(first)?, number(last)?);
            // RFC 9110: a last position below the first is invalid.
            (first <= last).then_some(RangeRequest::Bounded { first, last })
        }
    }
}

/// A decimal number of RFC 9110: one or more digits. A value above the
/// largest `u64` saturates there, which only matters for a position past
/// every object's end.
fn number(text: &str) -> Option<u64> {
    if text.is_empty() {
        return None;
    }
    text.bytes().try_fold(0u64, |n, digit| {
        let value = char::from(digit).to_digit(10)?;
        Some(n.saturating_mul(10).saturating_add(u64::from(value)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_ranges() {
        assert_eq!(
            parse_range(b"bytes=0-9"),
            Some(RangeRequest::Bounded { first: 0, last: 9 })
        );
        assert_eq!(parse_range(b"bytes=10-"), Some(RangeRequest::From(10)));
        assert_eq!(parse_range(b"bytes=-5"), Some(RangeRequest::Suffix(5)));
        assert_eq!(parse_range(b"bytes=-0"), Some(RangeRequest::Suffix(0)));
        assert_eq!(
            parse_range(b"Bytes=3-4"),
            Some(RangeRequest::Bounded { first: 3, last: 4 })
        );
        assert_eq!(
            parse_range(b"bytes=0-99999999999999999999999"),
            Some(RangeRequest::Bounded {
                first: 0,
                last: u64::MAX
            })
        );
    }

    #[test]
    fn spaces_and_tabs_around_the_value_and_the_positions_are_ignored() {
        assert_eq!(
            parse_range(b" \tbytes= 0 -\t9 \t"),
            Some(RangeRequest::Bounded { first: 0, last: 9 })
        );
        assert_eq!(parse_range(b"bytes=\t-5 "), Some(RangeRequest::Suffix(5)));
        // The unit ends at the `=`, with nothing in between.
        assert_eq!(parse_range(b"bytes =0-9"), None);
    }

    #[test]
    fn anything_else_is_ignored() {
        for value in [
            &b"bytes=0-1,4-5"[..],
            b"bytes=0-1,",
            b"bytes=",
            b"bytes=-",
            b"bytes=5-4",
            b"items=0-1",
            b"bytes 0-1",
            b"bytes=a-1",
            b"bytes=+1-2",
            b"bytes=1--2",
            b"\xff",
        ] {
            assert_eq!(parse_range(value), None, "{value:?}");
        }
    }
}
