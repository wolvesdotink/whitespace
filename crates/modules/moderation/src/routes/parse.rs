//! What a body, a path and a cursor may hold, and its refusal otherwise.

use std::collections::{BTreeMap, BTreeSet};

use axum::extract::Path;
use axum::extract::rejection::PathRejection;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::de::DeserializeOwned;
use ws_core::{Area, SignedRequest};
use ws_crypto::{ContentHash, derive_key};
use ws_protocol::{AccountId, ContentId, KeyId, TaggedFields, UnixTime};

use super::bodies::{NewComplaint, NewDecision, NewRemoval, NewReport, ReportedMessage};
use super::orders::NamedContent;
use crate::error::{Code, Failure};
use crate::store::{
    self, Basis, Marks, PageOf, Person, Position, Reported, Ruling, Sanction, ShownMessage,
    ShownMessages, TimePosition,
};
use crate::{Category, Closing, Ground, Outcome, hex};

/// The most characters, Unicode scalar values, an explanation may have.
pub const EXPLANATION_MAX_CHARS: usize = 2000;

/// The most characters of a reporter's name: room for any personal name,
/// and a bound on what a report stores.
pub(super) const NAME_MAX_CHARS: usize = 200;

/// The most characters of an email address: the longest path of RFC 5321,
/// section 4.5.3.1.3.
pub(super) const EMAIL_MAX_CHARS: usize = 254;

/// The most characters of the law a removal names: room for a provision
/// with the name of its act, and a bound on what a decision stores.
const LAW_MAX_CHARS: usize = 200;

/// `N` bytes from `2 * N` lowercase hex digits.
pub(super) fn parse_hex<const N: usize>(text: &[u8]) -> Option<[u8; N]> {
    let (pairs, rest) = text.as_chunks::<2>();
    if !rest.is_empty() || pairs.len() != N {
        return None;
    }
    let digit = |b: u8| match b {
        b'0'..=b'9' | b'a'..=b'f' => char::from(b).to_digit(16),
        _ => None,
    };
    let mut bytes = [0; N];
    for (byte, &[high, low]) in bytes.iter_mut().zip(pairs) {
        let value = digit(high)?.checked_mul(16)?.checked_add(digit(low)?)?;
        *byte = u8::try_from(value).ok()?;
    }
    Some(bytes)
}

pub(super) fn malformed(detail: &'static str) -> Failure {
    Failure::refuse(Code::Malformed, detail)
}

/// Text that holds no control character but line feed and tab.
pub(super) fn plain(text: &str) -> bool {
    !text
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
}

/// Text of 1 to `max` characters, not only white space, with no control
/// character but line feed and tab.
pub(super) fn bounded(text: &str, max: usize) -> bool {
    !text.trim().is_empty() && text.chars().count() <= max && plain(text)
}

/// A name: bounded text on one line, so with no control character at all
/// and neither of Unicode's two line separators.
pub(super) fn one_line(text: &str, max: usize) -> bool {
    bounded(text, max)
        && !text
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
}

/// An email address as far as the hub checks one: one `@` with text on
/// both sides, no white space or control character, at most 254
/// characters.
fn email_form(text: &str) -> bool {
    let mut parts = text.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && text.chars().count() <= EMAIL_MAX_CHARS
        && !text.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// The most messages one report hands over.
const MESSAGES_MAX: usize = 20;

/// The messages that a body shows, which nothing proves yet.
fn shown(
    sender: AccountId,
    group_id: [u8; 32],
    messages: &[ReportedMessage],
) -> Result<ShownMessages, Failure> {
    if !(1..=MESSAGES_MAX).contains(&messages.len()) {
        let detail = "A report of messages has 1 to 20 of them.";
        return Err(Failure::invalid("/messages", detail));
    }
    let digits = |text: &str| {
        parse_hex::<32>(text.as_bytes()).ok_or_else(|| {
            malformed("The device, tag and opening_key of a message are 64 lowercase hex digits.")
        })
    };
    let message = |one: &ReportedMessage| -> Result<ShownMessage, Failure> {
        Ok(ShownMessage {
            fields: TaggedFields {
                sender,
                sender_device: KeyId::from_bytes(digits(&one.device)?),
                group_id,
                epoch: one.epoch,
                received_at: UnixTime::from_secs(one.received_at),
            },
            tag: digits(&one.tag)?,
            opening_key: digits(&one.opening_key)?,
            plaintext: URL_SAFE_NO_PAD
                .decode(&one.plaintext)
                .map_err(|_| malformed("A plaintext is base64url without padding."))?,
        })
    };
    Ok(ShownMessages {
        sender,
        group_id,
        messages: messages.iter().map(message).collect::<Result<_, _>>()?,
    })
}

/// The one piece of content that `named` names.
pub(super) fn parse_named(named: &NamedContent) -> Result<Reported, Failure> {
    let id = |text: &Option<String>| {
        text.as_deref()
            .map(ContentId::from_text)
            .transpose()
            .map_err(|_| malformed("A post, comment or story id is 66 lowercase hex digits."))
    };
    let short = |text: &Option<String>| {
        text.as_deref()
            .map(|text| parse_hex::<16>(text.as_bytes()))
            .map(|id| {
                id.ok_or_else(|| {
                    malformed("The id of an account or a page is 32 lowercase hex digits.")
                })
            })
            .transpose()
    };
    Ok(
        match (
            id(&named.post_id)?,
            id(&named.comment_id)?,
            id(&named.story_id)?,
            short(&named.account)?,
            short(&named.organisation_id)?,
            short(&named.project_id)?,
        ) {
            (Some(post_id), None, None, None, None, None) => Reported::Post(post_id),
            (Some(post_id), Some(comment_id), None, None, None, None) => Reported::Comment {
                comment_id,
                post_id,
            },
            (None, None, Some(story_id), None, None, None) => Reported::Story(story_id),
            (None, None, None, Some(account), None, None) => {
                Reported::Profile(AccountId::from_bytes(account))
            }
            (None, None, None, None, Some(id), None) => Reported::Page(PageOf::Organisation, id),
            (None, None, None, None, None, Some(id)) => Reported::Page(PageOf::Project, id),
            _ => {
                return Err(malformed(
                    "A report or an order names a post, a comment with its post, a story, a \
                 profile's account, an organisation, or a project.",
                ));
            }
        },
    )
}

/// The report a body states, or the refusal of its first broken rule.
pub(super) fn parse_report(body: NewReport) -> Result<store::Report, Failure> {
    let content = NamedContent {
        post_id: body.post_id,
        comment_id: body.comment_id,
        story_id: body.story_id,
        account: body.account,
        organisation_id: body.organisation_id,
        project_id: body.project_id,
    };
    let group_id = body
        .group_id
        .as_deref()
        .map(|text| {
            parse_hex::<32>(text.as_bytes())
                .ok_or_else(|| malformed("The id of a conversation is 64 lowercase hex digits."))
        })
        .transpose()?;
    if group_id.is_none() && !body.messages.is_empty() {
        return Err(malformed("Messages are reported with their group_id."));
    }
    // An order of an authority names no request and no messages: nobody outside
    // the request or the conversation can know its id.
    let named = match (body.collaboration_request_id, group_id) {
        (None, None) => parse_named(&content)?,
        (None, Some(group_id)) => {
            let Reported::Profile(sender) = parse_named(&content)? else {
                return Err(malformed(
                    "A report of messages names their sender and conversation, and nothing else.",
                ));
            };
            Reported::Messages(shown(sender, group_id, &body.messages)?)
        }
        (Some(id), None) if content == NamedContent::default() => {
            let id = parse_hex(id.as_bytes());
            Reported::Request(id.ok_or_else(|| {
                malformed("The id of a request to work together is 32 lowercase hex digits.")
            })?)
        }
        (Some(_), _) => {
            return Err(malformed(
                "A report of a request to work together names nothing else.",
            ));
        }
    };
    if !bounded(&body.explanation, EXPLANATION_MAX_CHARS) {
        return Err(Failure::invalid(
            "/explanation",
            "The explanation is 1 to 2000 characters of plain text.",
        ));
    }
    let asks_contact =
        body.ground == Ground::Illegal && body.category != Category::ChildSexualAbuse;
    match (body.ground, body.good_faith) {
        (Ground::Illegal, Some(true)) | (Ground::Guideline, None) => {}
        (Ground::Illegal, _) => {
            return Err(Failure::invalid(
                "/good_faith",
                "A report of illegal content states good faith as true.",
            ));
        }
        (Ground::Guideline, Some(_)) => {
            return Err(Failure::invalid(
                "/good_faith",
                "Only a report of illegal content states good faith.",
            ));
        }
    }
    let contact = match (asks_contact, body.name, body.email) {
        (false, None, None) => None,
        (false, ..) => {
            return Err(Failure::invalid(
                "/name",
                "Only a report of illegal content outside child sexual abuse gives a name and an \
                 email address.",
            ));
        }
        (true, Some(name), _) if !one_line(&name, NAME_MAX_CHARS) => {
            return Err(Failure::invalid(
                "/name",
                "The name is 1 to 200 characters on one line.",
            ));
        }
        (true, None, _) => {
            return Err(Failure::invalid(
                "/name",
                "A report of illegal content gives the reporter's name.",
            ));
        }
        (true, Some(name), Some(email)) if email_form(&email) => Some((name, email)),
        (true, Some(_), _) => {
            return Err(Failure::invalid(
                "/email",
                "A report of illegal content gives an email address with one @ and text on \
                 both sides.",
            ));
        }
    };
    Ok(store::Report {
        named,
        category: body.category,
        ground: body.ground,
        explanation: body.explanation,
        contact,
    })
}

/// What stands for a report without an account: the code its reporter gets,
/// which follows from the `request_id` their client chose, so that a repeat
/// after a lost answer gets the same one. Only the hub's answer gives the
/// code: who holds one knows that the hub took the report.
pub(super) fn code_of(request_id: Option<&str>) -> Result<[u8; 16], Failure> {
    let bytes = request_id
        .and_then(|text| parse_hex::<32>(text.as_bytes()))
        .ok_or_else(|| {
            malformed("A report without an account has a request_id of 64 lowercase hex digits.")
        })?;
    let key = derive_key("whitespace/moderation/v1/report-code", &[&bytes]);
    let (code, _) = key
        .export_bytes()
        .split_first_chunk()
        .ok_or(Failure::Internal("a derived key is shorter than a code"))?;
    Ok(*code)
}

/// The person `code` stands for.
pub(super) fn person_of(code: &[u8; 16]) -> Person {
    Person::Code(*ContentHash::of(code).as_bytes())
}

/// The person a body names by their code.
pub(super) fn parse_code(code: &str) -> Result<Person, Failure> {
    parse_hex(code.as_bytes())
        .map(|code| person_of(&code))
        .ok_or_else(|| malformed("A code is 32 lowercase hex digits."))
}

/// The body of a request nobody signed. The refusal quotes nothing of it.
pub(super) fn unsigned_json<T: DeserializeOwned>(body: &[u8]) -> Result<T, Failure> {
    serde_json::from_slice(body).map_err(|_| malformed("The body is not JSON of this shape."))
}

/// Takes the unfounded reports out of the decision `body` states.
pub(super) fn parse_unfounded(body: &mut NewDecision) -> Result<Marks, Failure> {
    let unfounded = std::mem::take(&mut body.unfounded);
    if !unfounded.is_empty() && body.outcome != Outcome::NoAction {
        let detail = "Only a decision of no action calls reports unfounded.";
        return Err(Failure::invalid_decision("/unfounded", detail));
    }
    let id = |id: &str| parse_hex(id.as_bytes());
    let marks = unfounded
        .into_iter()
        .map(|(report, measure)| Some((id(&report)?, measure)));
    let marks = marks.collect::<Option<_>>();
    marks.ok_or_else(|| malformed("A report id is 32 lowercase hex digits."))
}

/// Takes the known pictures out of the decision `body` states.
pub(super) fn parse_known(body: &mut NewDecision) -> Result<BTreeSet<ContentId>, Failure> {
    let known = std::mem::take(&mut body.known_images);
    let ids = known.iter().map(|id| ContentId::from_text(id));
    let ids = ids.collect::<Result<_, _>>();
    ids.map_err(|_| malformed("A known picture is named by its content id."))
}

/// The decision a body states, or the refusal of its first broken rule.
pub(super) fn parse_decision(body: NewDecision) -> Result<store::Decision, Failure> {
    if !bounded(&body.explanation, EXPLANATION_MAX_CHARS) {
        return Err(Failure::invalid_decision(
            "/explanation",
            "The explanation is 1 to 2000 characters of plain text.",
        ));
    }
    let sanction = match (body.suspend_until, body.close_account) {
        (None, None) => None,
        (Some(until), None) => Some(Sanction::Suspend(until)),
        (None, Some(closing)) => Some(Sanction::Close(closing)),
        (Some(_), Some(_)) => {
            return Err(Failure::invalid_decision(
                "/close_account",
                "A decision suspends an author or closes their account, not both.",
            ));
        }
    };
    let breach = match body.outcome {
        Outcome::Warned => Ruling::Warned,
        Outcome::NoAction
        | Outcome::Removed
        | Outcome::TopicRemoved
        | Outcome::AreaRemoved
        | Outcome::MarkedAsAd
        | Outcome::AppealUpheld
        | Outcome::AppealRejected => Ruling::Removed,
    };
    let ruling = match (body.outcome, body.ground, body.law, body.rule) {
        (Outcome::NoAction, None, None, None) => Ruling::NoAction(body.not_followed),
        (Outcome::AppealUpheld, None, None, None) => Ruling::AppealUpheld,
        (Outcome::AppealRejected, None, None, None) => Ruling::AppealRejected,
        (Outcome::AppealUpheld | Outcome::AppealRejected, ..) => {
            return Err(Failure::invalid_decision(
                "/ground",
                "An appeal decision names no ground, law or rule.",
            ));
        }
        (Outcome::NoAction, ..) => {
            return Err(Failure::invalid_decision(
                "/ground",
                "A decision of no action names no ground, law or rule.",
            ));
        }
        (Outcome::TopicRemoved, Some(Ground::Guideline), None, Some(rule)) => {
            let topic = body.topic.clone().filter(|topic| one_line(topic, 100));
            let topic = topic.ok_or_else(|| {
                Failure::invalid_decision("/topic", "Name the topic that the post has.")
            })?;
            Ruling::TopicRemoved(rule, topic)
        }
        (Outcome::TopicRemoved, ..) => {
            return Err(Failure::invalid_decision(
                "/rule",
                "Taking a topic off names the ground guideline, a rule and no law.",
            ));
        }
        (Outcome::AreaRemoved, Some(Ground::Guideline), None, Some(rule)) => {
            let area = body.area.clone().filter(|id| Area::from_id(id).is_some());
            let area = area.ok_or_else(|| {
                Failure::invalid_decision("/area", "Name the place that the post is about.")
            })?;
            Ruling::AreaRemoved(rule, area)
        }
        (Outcome::AreaRemoved, ..) => {
            return Err(Failure::invalid_decision(
                "/rule",
                "Taking a place off names the ground guideline, a rule and no law.",
            ));
        }
        (Outcome::MarkedAsAd, Some(Ground::Guideline), None, Some(Category::UnlabelledAd)) => {
            Ruling::MarkedAsAd
        }
        (Outcome::MarkedAsAd, ..) => {
            return Err(Failure::invalid_decision(
                "/rule",
                "The mark names the ground guideline, the rule unlabelled_ad and no law.",
            ));
        }
        (Outcome::Removed | Outcome::Warned, None, ..) => {
            return Err(Failure::invalid_decision(
                "/ground",
                "A removal or a warning names its ground, illegal or guideline.",
            ));
        }
        (Outcome::Removed | Outcome::Warned, Some(Ground::Illegal), _, Some(_)) => {
            return Err(Failure::invalid_decision(
                "/rule",
                "A removal of illegal content names a law, not a guideline rule.",
            ));
        }
        (Outcome::Removed | Outcome::Warned, Some(Ground::Illegal), Some(law), None)
            if one_line(&law, LAW_MAX_CHARS) =>
        {
            let basis = Basis::Illegal {
                law,
                delist_media: body.delist_media,
                terrorist: body.terrorist,
            };
            breach(basis, sanction)
        }
        (Outcome::Removed | Outcome::Warned, Some(Ground::Illegal), _, None) => {
            return Err(Failure::invalid_decision(
                "/law",
                "A removal of illegal content names the law, 1 to 200 characters on one line.",
            ));
        }
        (Outcome::Removed | Outcome::Warned, Some(Ground::Guideline), Some(_), _) => {
            return Err(Failure::invalid_decision(
                "/law",
                "A removal for the guideline names a rule, not a law.",
            ));
        }
        (Outcome::Removed | Outcome::Warned, Some(Ground::Guideline), None, Some(_))
            if body.close_account == Some(Closing::Grave) =>
        {
            return Err(Failure::invalid_decision(
                "/close_account",
                "Only illegal content is so grave that no warning is due.",
            ));
        }
        (Outcome::Removed | Outcome::Warned, Some(Ground::Guideline), None, Some(rule)) => {
            breach(Basis::Guideline(rule), sanction)
        }
        (Outcome::Removed | Outcome::Warned, Some(Ground::Guideline), None, None) => {
            return Err(Failure::invalid_decision(
                "/rule",
                "A removal for the guideline names the rule the content breaks.",
            ));
        }
    };
    if body.delist_media && !ruling.delists_media() {
        return Err(Failure::invalid_decision(
            "/delist_media",
            "Only a removal or a warning for illegal content delists its media.",
        ));
    }
    if body.terrorist && !ruling.terrorist() {
        return Err(Failure::invalid_decision(
            "/terrorist",
            "Only a removal of illegal content is one of terrorist content.",
        ));
    }
    if (body.suspend_until, body.close_account) != ruling.sanction_columns() {
        return Err(Failure::invalid_decision(
            if body.close_account.is_some() {
                "/close_account"
            } else {
                "/suspend_until"
            },
            "Only a removal or a warning suspends an author or closes their account.",
        ));
    }
    if body.topic.as_deref() != ruling.topic() {
        return Err(Failure::invalid_decision(
            "/topic",
            "Only topic_removed names a topic.",
        ));
    }
    if body.area.as_deref() != ruling.area() {
        return Err(Failure::invalid_decision(
            "/area",
            "Only area_removed names a place.",
        ));
    }
    if body.not_followed != ruling.not_followed() {
        return Err(Failure::invalid_decision(
            "/not_followed",
            "Only no action says why an order is not followed.",
        ));
    }
    let mut fields = body.fields;
    fields.sort_unstable();
    fields.dedup();
    let mut messages = body.messages;
    messages.sort_unstable();
    messages.dedup();
    if messages.is_empty() == matches!(ruling, Ruling::Warned(..)) {
        return Err(Failure::invalid_decision(
            "/messages",
            "A warning names the messages it is about, and no other decision names any.",
        ));
    }
    Ok(store::Decision {
        ruling,
        explanation: body.explanation,
        fields,
        matched: body.matched,
        messages,
    })
}

/// The removal of a reversal, checked by the rules of a case's removal;
/// a refusal names the member under `/removal`.
pub(super) fn parse_removal(body: NewRemoval) -> Result<store::Decision, Failure> {
    let decision = NewDecision {
        outcome: if body.messages.is_empty() {
            Outcome::Removed
        } else {
            Outcome::Warned
        },
        ground: body.ground,
        law: body.law,
        rule: body.rule,
        explanation: body.explanation,
        delist_media: body.delist_media,
        terrorist: body.terrorist,
        suspend_until: None,
        close_account: None,
        fields: body.fields,
        topic: None,
        area: None,
        unfounded: BTreeMap::new(),
        not_followed: None,
        matched: None,
        known_images: Vec::new(),
        messages: body.messages,
    };
    parse_decision(decision).map_err(|failure| match failure {
        Failure::Refused {
            code,
            detail,
            pointer,
        } => Failure::Refused {
            code,
            detail,
            pointer: pointer.map(|pointer| match pointer {
                "/explanation" => "/removal/explanation",
                "/ground" => "/removal/ground",
                "/law" => "/removal/law",
                "/rule" => "/removal/rule",
                "/delist_media" => "/removal/delist_media",
                "/terrorist" => "/removal/terrorist",
                _ => "/removal",
            }),
        },
        other @ (Failure::Problem(_)
        | Failure::Busy
        | Failure::Database(_)
        | Failure::Internal(_)) => other,
    })
}

/// Whether the query names an organisation to act for. Refuses any other
/// parameter. Whoever reads the role refuses one that is there twice.
pub(super) fn organisation_query(signed: &SignedRequest) -> Result<bool, Failure> {
    let is_known = |(name, _): &(Vec<u8>, Vec<u8>)| name == b"organisation";
    if !signed.query_pairs().iter().all(is_known) {
        return Err(malformed("This route takes no query but `organisation`."));
    }
    Ok(!signed.query_pairs().is_empty())
}

/// The one value of the query's `cursor`, or `None` without one.
pub(super) fn one_cursor<'a>(
    cursors: impl Iterator<Item = &'a [u8]>,
) -> Result<Option<&'a [u8]>, Failure> {
    match cursors.collect::<Vec<_>>().as_slice() {
        [] => Ok(None),
        [one] => Ok(Some(one)),
        _ => Err(malformed("The query names at most one cursor.")),
    }
}

pub(super) fn invalid_cursor() -> Failure {
    Failure::refuse(Code::InvalidCursor, "The cursor is malformed.")
}

/// The cursor after the last entry of a full page, or `None`.
pub(super) fn next_cursor<T>(page: &[T], cursor: impl FnOnce(&T) -> String) -> Option<String> {
    page.last()
        .filter(|_| i64::try_from(page.len()) == Ok(store::PAGE))
        .map(cursor)
}

/// When the last case a page served is due, 8 bytes, whether it is urgent and
/// whether it is `illegal`, 1 byte each, 1 for yes, and the 8 bytes of its seq,
/// in hex.
pub(super) fn cursor((due, urgent, illegal, seq): Position) -> String {
    let mut bytes = due.to_be_bytes().to_vec();
    bytes.extend([u8::from(urgent), u8::from(illegal)]);
    bytes.extend_from_slice(&seq.to_be_bytes());
    hex(&bytes)
}

pub(super) fn read_cursor(value: &[u8]) -> Result<Position, Failure> {
    let (due, rest) = value.split_at_checked(16).ok_or_else(invalid_cursor)?;
    let due = parse_hex::<8>(due).ok_or_else(invalid_cursor)?;
    let [urgent, illegal, seq @ ..] = parse_hex::<10>(rest).ok_or_else(invalid_cursor)?;
    let flag = |byte| match byte {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(invalid_cursor()),
    };
    Ok((
        i64::from_be_bytes(due),
        flag(urgent)?,
        flag(illegal)?,
        i64::from_be_bytes(seq),
    ))
}

pub(super) fn case_id_of(path: Result<Path<String>, PathRejection>) -> Result<[u8; 16], Failure> {
    path.ok()
        .and_then(|Path(text)| parse_hex::<16>(text.as_bytes()))
        .ok_or_else(|| malformed("A case id is 32 lowercase hex digits."))
}

/// The 8 bytes of the time and the 16 of the id of the last entry a page
/// served, in hex.
pub(super) fn time_cursor((at, id): TimePosition) -> String {
    let mut bytes = at.to_be_bytes().to_vec();
    bytes.extend_from_slice(&id);
    hex(&bytes)
}

/// The position of the query's `cursor`, or `None` without one.
pub(super) fn read_time_cursor(signed: &SignedRequest) -> Result<Option<TimePosition>, Failure> {
    let Some(value) = one_cursor(signed.query_values(b"cursor"))? else {
        return Ok(None);
    };
    let (at, id) = value.split_at_checked(16).ok_or_else(invalid_cursor)?;
    let at = parse_hex::<8>(at).ok_or_else(invalid_cursor)?;
    let id = parse_hex::<16>(id).ok_or_else(invalid_cursor)?;
    Ok(Some((i64::from_be_bytes(at), id)))
}

/// The decision a complaint names and its reasons, or the refusal of its
/// first broken rule. The reasons follow the rule of a report's
/// explanation.
pub(super) fn parse_complaint(body: NewComplaint) -> Result<(store::Contested, String), Failure> {
    let id = |text: &str| {
        parse_hex::<16>(text.as_bytes())
            .ok_or_else(|| malformed("An id is 32 lowercase hex digits."))
    };
    let contested = match (body.case_id, body.report_id) {
        (Some(case_id), None) => store::Contested::Case(id(&case_id)?),
        (None, Some(report_id)) => store::Contested::Report(id(&report_id)?),
        _ => {
            return Err(malformed(
                "A complaint names either a case_id or a report_id.",
            ));
        }
    };
    complaint_text(body.explanation).map(|text| (contested, text))
}

/// The reasons of a complaint, or their refusal.
pub(super) fn complaint_text(explanation: String) -> Result<String, Failure> {
    if !bounded(&explanation, EXPLANATION_MAX_CHARS) {
        return Err(Failure::Refused {
            code: Code::InvalidComplaint,
            detail: "The explanation is 1 to 2000 characters of plain text.",
            pointer: Some("/explanation"),
        });
    }
    Ok(explanation)
}
