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
/// (RFC 9110 section 5.3).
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
        let holds = conditions.next().is_none()
            && condition
                .to_str()
                .is_ok_and(|value| value.trim_matches([' ', '\t']) == etag);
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
/// or names `etag`.
fn listed(headers: &HeaderMap, name: header::HeaderName, etag: &str, how: Comparison) -> bool {
    headers.get_all(name).iter().any(|value| {
        value
            .to_str()
            .is_ok_and(|value| members(value).any(|member| member.matches(etag, how)))
    })
}

/// One member of an entity-tag list.
#[derive(Debug, PartialEq, Eq)]
enum Member<'a> {
    Any,
    Tag { weak: bool, quoted: &'a str },
    Other,
}

impl Member<'_> {
    fn matches(&self, etag: &str, how: Comparison) -> bool {
        match self {
            Self::Any => true,
            Self::Tag { weak, quoted } => (!weak || how == Comparison::Weak) && *quoted == etag,
            Self::Other => false,
        }
    }
}

/// The members of one field line of `If-Match` or `If-None-Match`: `*`,
/// or entity tags separated by commas. A tag runs from its opening quote
/// to the next quote, so a comma inside a tag does not split it. A member
/// that is neither is [`Member::Other`] and matches nothing.
fn members(value: &str) -> impl Iterator<Item = Member<'_>> {
    let mut rest = value;
    std::iter::from_fn(move || {
        rest = rest.trim_start_matches([' ', '\t', ',']);
        if rest.is_empty() {
            return None;
        }
        let (weak, body) = match rest.strip_prefix("W/") {
            Some(body) => (true, body),
            None => (false, rest),
        };
        if let Some(inner) = body.strip_prefix('"')
            && let Some(end) = inner.find('"')
        {
            let quoted = &body[..end + 2];
            rest = &body[end + 2..];
            // Only a separator may follow a tag.
            let next = rest.trim_start_matches([' ', '\t']);
            if next.is_empty() || next.starts_with(',') {
                return Some(Member::Tag { weak, quoted });
            }
        }
        if let Some(after) = rest.strip_prefix('*') {
            let next = after.trim_start_matches([' ', '\t']);
            if next.is_empty() || next.starts_with(',') {
                rest = after;
                return Some(Member::Any);
            }
        }
        // Skip to the next comma.
        let end = rest.find(',').unwrap_or(rest.len());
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
        let mut headers = HeaderMap::new();
        for (name, value) in lines {
            headers.append(name.clone(), HeaderValue::from_static(value));
        }
        headers
    }

    #[test]
    fn list_members() {
        let all: Vec<_> = members(" \"x\" ,W/\"01ab\", *, junk, \"a,b\"").collect();
        assert_eq!(
            all,
            [
                Member::Tag {
                    weak: false,
                    quoted: "\"x\""
                },
                Member::Tag {
                    weak: true,
                    quoted: "\"01ab\""
                },
                Member::Any,
                Member::Other,
                Member::Tag {
                    weak: false,
                    quoted: "\"a,b\""
                },
            ]
        );
        assert_eq!(members("\"x\"y").collect::<Vec<_>>(), [Member::Other]);
        assert_eq!(members(",, ,").count(), 0);
    }

    #[test]
    fn preconditions() {
        use header::{IF_MATCH, IF_NONE_MATCH};
        for (lines, expected) in [
            (vec![], Precondition::Pass),
            (vec![(IF_MATCH, "*")], Precondition::Pass),
            (vec![(IF_MATCH, "\"x\", \"01ab\"")], Precondition::Pass),
            (
                vec![(IF_MATCH, "\"x\""), (IF_MATCH, ETAG)],
                Precondition::Pass,
            ),
            (vec![(IF_MATCH, "W/\"01ab\"")], Precondition::Failed),
            (vec![(IF_MATCH, "\"x\"")], Precondition::Failed),
            (
                vec![(IF_NONE_MATCH, "W/\"01ab\"")],
                Precondition::NotModified,
            ),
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
