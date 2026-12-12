//! The conditional requests of RFC 9110 section 13 that the object
//! endpoint evaluates, and the choice of a range (section 8.2 of the
//! binding).
//!
//! An object's entity tag is its content id in double quotes, and it has
//! no modification date: the binding sends no `Last-Modified`. So
//! `If-Unmodified-Since` and `If-Modified-Since` are ignored, as RFC 9110
//! section 13.1.3 and 13.1.4 ask without a date, and an `If-Range` that
//! holds a date never matches.

use axum::http::{HeaderMap, header};
use ws_storage::RangeRequest;

use crate::range::parse_range;

/// What the preconditions of RFC 9110 section 13.2.2, steps 1 to 4, say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Precondition {
    /// Every precondition holds, or there is none.
    Pass,
    /// `If-None-Match` names the object's tag: `304` for `GET` and `HEAD`.
    NotModified,
    /// `If-Match` names no tag of the object: `412`.
    Failed,
}

/// Evaluates `If-Match` and then `If-None-Match` against `etag`, the
/// quoted content id. Every field line of one field counts, as one list
/// (RFC 9110 section 5.3). The field lines are read as bytes, so a line
/// that holds obs-text, which an opaque tag may, still counts.
pub(crate) fn evaluate(headers: &HeaderMap, etag: &str) -> Precondition {
    if headers.contains_key(header::IF_MATCH)
        && !listed(headers, header::IF_MATCH, etag, Comparison::Strong)
    {
        return Precondition::Failed;
    }
    if headers.contains_key(header::IF_NONE_MATCH)
        && listed(headers, header::IF_NONE_MATCH, etag, Comparison::Weak)
    {
        return Precondition::NotModified;
    }
    Precondition::Pass
}

/// The range a `GET` asks for, after the preconditions passed: `None` if
/// the provider sends the whole object.
///
/// - More than one `Range` field line is treated as a header that asks
///   for more than one range: ignored (section 8.2).
/// - A `Range` that does not parse as one byte range is ignored.
/// - An `If-Range` that does not hold makes the range ignored (RFC 9110
///   section 13.1.5): it holds only if it is exactly one field line with
///   one strong entity tag equal to `etag`. A weak tag, a date, a list or
///   anything else does not hold.
pub(crate) fn requested_range(headers: &HeaderMap, etag: &str) -> Option<RangeRequest> {
    let mut ranges = headers.get_all(header::RANGE).iter();
    let range = ranges.next()?;
    if ranges.next().is_some() {
        return None;
    }
    let request = parse_range(range.as_bytes())?;
    let mut conditions = headers.get_all(header::IF_RANGE).iter();
    if let Some(condition) = conditions.next() {
        let holds =
            conditions.next().is_none() && trim_ows(condition.as_bytes()) == etag.as_bytes();
        if !holds {
            return None;
        }
    }
    Some(request)
}

/// How a precondition compares an entity tag, RFC 9110 section 8.8.3.2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Comparison {
    Strong,
    Weak,
}

/// Whether the field `name`, all its field lines read as one list, is `*`
/// or names `etag`. `*` counts only as the whole combined field value: one
/// field line that holds nothing else (RFC 9110 sections 13.1.1 and
/// 13.1.2). Two lines combine with a comma, so they are never `*`.
fn listed(headers: &HeaderMap, name: header::HeaderName, etag: &str, how: Comparison) -> bool {
    let mut lines = headers.get_all(&name).iter();
    if let (Some(only), None) = (lines.next(), lines.next())
        && trim_ows(only.as_bytes()) == b"*"
    {
        return true;
    }
    headers
        .get_all(name)
        .iter()
        .any(|line| members(line.as_bytes()).any(|member| member.matches(etag.as_bytes(), how)))
}

/// `value` without the spaces and tabs around it.
fn trim_ows(value: &[u8]) -> &[u8] {
    let is_ows = |byte: &u8| *byte == b' ' || *byte == b'\t';
    let start = value.iter().position(|b| !is_ows(b)).unwrap_or(value.len());
    let end = value
        .iter()
        .rposition(|b| !is_ows(b))
        .map_or(start, |end| end + 1);
    &value[start..end]
}

/// One member of an entity-tag list.
#[derive(Debug, PartialEq, Eq)]
enum Member<'a> {
    /// An entity tag; `quoted` holds its quotes.
    Tag { weak: bool, quoted: &'a [u8] },
    /// Anything else, `*` included. It matches nothing.
    Other,
}

impl Member<'_> {
    fn matches(&self, etag: &[u8], how: Comparison) -> bool {
        match self {
            Self::Tag { weak, quoted } => (!weak || how == Comparison::Weak) && *quoted == etag,
            Self::Other => false,
        }
    }
}

/// The members of one field line of `If-Match` or `If-None-Match`: entity
/// tags separated by commas, with empty members skipped. A tag runs from
/// its opening quote to the next quote, whatever bytes lie between, so a
/// comma or obs-text inside a tag neither splits it nor hides the tags
/// after it. Only `W/` in uppercase makes a tag weak. A member that is not
/// a tag is [`Member::Other`].
fn members(value: &[u8]) -> impl Iterator<Item = Member<'_>> {
    let mut rest = value;
    std::iter::from_fn(move || {
        let skip = rest
            .iter()
            .position(|b| !matches!(b, b' ' | b'\t' | b','))
            .unwrap_or(rest.len());
        rest = &rest[skip..];
        if rest.is_empty() {
            return None;
        }
        let (weak, body) = match rest.strip_prefix(b"W/") {
            Some(body) => (true, body),
            None => (false, rest),
        };
        if let Some(inner) = body.strip_prefix(b"\"")
            && let Some(end) = inner.iter().position(|b| *b == b'"')
        {
            let quoted = &body[..end + 2];
            rest = &body[end + 2..];
            // Only a separator may follow a tag.
            let next = trim_ows(rest);
            if next.is_empty() || next.starts_with(b",") {
                return Some(Member::Tag { weak, quoted });
            }
        }
        // Skip to the next comma.
        let end = rest.iter().position(|b| *b == b',').unwrap_or(rest.len());
        rest = &rest[end..];
        Some(Member::Other)
    })
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    const ETAG: &str = "\"01ab\"";

    fn headers(lines: &[(header::HeaderName, &'static str)]) -> HeaderMap {
        let raw: Vec<_> = lines
            .iter()
            .map(|(name, value)| (name.clone(), value.as_bytes()))
            .collect();
        raw_headers(&raw)
    }

    fn raw_headers(lines: &[(header::HeaderName, &[u8])]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in lines {
            headers.append(name.clone(), HeaderValue::from_bytes(value).unwrap());
        }
        headers
    }

    fn tag(weak: bool, quoted: &[u8]) -> Member<'_> {
        Member::Tag { weak, quoted }
    }

    #[test]
    fn list_members() {
        let all: Vec<_> = members(b" \"x\" ,W/\"01ab\", *, junk, \"a,b\", w/\"01ab\"").collect();
        assert_eq!(
            all,
            [
                tag(false, b"\"x\""),
                tag(true, b"\"01ab\""),
                // `*` is no member of a list.
                Member::Other,
                Member::Other,
                tag(false, b"\"a,b\""),
                // Only `W/` in uppercase is weak.
                Member::Other,
            ]
        );
        assert_eq!(members(b"\"x\"y").collect::<Vec<_>>(), [Member::Other]);
        assert_eq!(members(b",, ,").count(), 0);
        // Obs-text inside a tag is part of the tag, and the tags after it
        // still count.
        assert_eq!(
            members(b"\"\xff\", \"01ab\"").collect::<Vec<_>>(),
            [tag(false, b"\"\xff\""), tag(false, b"\"01ab\"")]
        );
    }

    #[test]
    fn preconditions() {
        use header::{IF_MATCH, IF_NONE_MATCH};
        for (lines, expected) in [
            (vec![], Precondition::Pass),
            (vec![(IF_MATCH, "*")], Precondition::Pass),
            (vec![(IF_MATCH, " * ")], Precondition::Pass),
            (vec![(IF_MATCH, "\"x\", \"01ab\"")], Precondition::Pass),
            (vec![(IF_MATCH, ", ,\"x\",, \"01ab\",")], Precondition::Pass),
            (vec![(IF_MATCH, "\"a,b\", \"01ab\"")], Precondition::Pass),
            (
                vec![(IF_MATCH, "\"x\""), (IF_MATCH, ETAG)],
                Precondition::Pass,
            ),
            (vec![(IF_MATCH, "W/\"01ab\"")], Precondition::Failed),
            (vec![(IF_MATCH, "\"x\"")], Precondition::Failed),
            // `*` is the whole field value or nothing.
            (vec![(IF_MATCH, "*, \"x\"")], Precondition::Failed),
            (
                vec![(IF_MATCH, "*"), (IF_MATCH, "\"x\"")],
                Precondition::Failed,
            ),
            (vec![(IF_MATCH, "*, \"01ab\"")], Precondition::Pass),
            (
                vec![(IF_NONE_MATCH, "W/\"01ab\"")],
                Precondition::NotModified,
            ),
            (vec![(IF_NONE_MATCH, "w/\"01ab\"")], Precondition::Pass),
            (vec![(IF_NONE_MATCH, "*")], Precondition::NotModified),
            (vec![(IF_NONE_MATCH, "\"x\", *")], Precondition::Pass),
            (
                vec![(IF_NONE_MATCH, "\"x\""), (IF_NONE_MATCH, ETAG)],
                Precondition::NotModified,
            ),
            (vec![(IF_NONE_MATCH, "\"x\"")], Precondition::Pass),
            // If-Match goes first.
            (
                vec![(IF_MATCH, "\"x\""), (IF_NONE_MATCH, ETAG)],
                Precondition::Failed,
            ),
        ] {
            assert_eq!(evaluate(&headers(&lines), ETAG), expected, "{lines:?}");
        }
    }

    #[test]
    fn obs_text_in_a_tag_hides_no_other_tag() {
        use header::{IF_MATCH, IF_NONE_MATCH};
        let line: &[u8] = b"\"\xff\", \"01ab\"";
        assert_eq!(
            evaluate(&raw_headers(&[(IF_NONE_MATCH, line)]), ETAG),
            Precondition::NotModified
        );
        assert_eq!(
            evaluate(&raw_headers(&[(IF_MATCH, line)]), ETAG),
            Precondition::Pass
        );
        assert_eq!(
            evaluate(&raw_headers(&[(IF_MATCH, b"\"\xff\"")]), ETAG),
            Precondition::Failed
        );
    }

    #[test]
    fn ranges_and_if_range() {
        use header::{IF_RANGE, RANGE};
        let one = Some(RangeRequest::Bounded { first: 0, last: 1 });
        for (lines, expected) in [
            (vec![(RANGE, "bytes=0-1")], one),
            (vec![(RANGE, "bytes=0-1"), (IF_RANGE, ETAG)], one),
            (vec![(RANGE, "bytes=0-1"), (IF_RANGE, " \"01ab\" ")], one),
            (vec![(RANGE, "bytes=0-1"), (IF_RANGE, "\"other\"")], None),
            (vec![(RANGE, "bytes=0-1"), (IF_RANGE, "W/\"01ab\"")], None),
            (
                vec![
                    (RANGE, "bytes=0-1"),
                    (IF_RANGE, "Sat, 01 Jan 2050 00:00:00 GMT"),
                ],
                None,
            ),
            (
                vec![(RANGE, "bytes=0-1"), (IF_RANGE, ETAG), (IF_RANGE, ETAG)],
                None,
            ),
            (vec![(RANGE, "bytes=0-1"), (RANGE, "bytes=0-1")], None),
            (vec![(IF_RANGE, ETAG)], None),
        ] {
            assert_eq!(
                requested_range(&headers(&lines), ETAG),
                expected,
                "{lines:?}"
            );
        }
    }
}
