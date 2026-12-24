//! The messages of a conversation that a case is about.

use std::collections::HashMap;
use std::fmt;

use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgPool, Row};
use ws_core::MessageChecker;
use ws_crypto::SymmetricKey;
use ws_protocol::message::{MessageContent, ReplyTo, read};
use ws_protocol::{AccountId, ContentId, TaggedFields};

use super::cases::COMPLAINT_SECS;
use super::{BATCH, id16};
use crate::error::Failure;

/// A reported message as its case keeps it.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct CaseMessage {
    pub(crate) id: [u8; 16],
    /// When the hub took it, by the hub clock.
    pub(crate) received_at: i64,
    /// The id of the message of the same account that it answers.
    pub(crate) replies_to: Option<[u8; 16]>,
    /// Whether it answers a message of another account. The id of that one is
    /// not kept: its sender chose it, and could choose that of a message here.
    pub(crate) replies_to_other: bool,
    /// Whether it answers a story. Its id is not kept either: nothing proves
    /// that there is such a story.
    pub(crate) replies_to_story: bool,
    pub(crate) text: String,
}

/// Leaves the text out: it is for a moderator alone.
impl fmt::Debug for CaseMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CaseMessage(..)")
    }
}

/// A message as a report shows it.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ShownMessage {
    pub(crate) fields: TaggedFields,
    pub(crate) tag: [u8; 32],
    pub(crate) opening_key: [u8; 32],
    pub(crate) plaintext: Vec<u8>,
}

/// Messages that one account sent to one conversation, as a report says.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ShownMessages {
    pub(crate) sender: AccountId,
    pub(crate) group_id: [u8; 32],
    pub(crate) messages: Vec<ShownMessage>,
}

/// Leaves everything out: the conversation is in no log.
impl fmt::Debug for ShownMessages {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ShownMessages(..)")
    }
}

impl ShownMessages {
    /// The messages in the order in which the hub took them, each proven by the
    /// hub's tag on it, or the refusal of the first that is not. With them the
    /// content id of the sender, the conversation and the tags.
    ///
    /// The answer says whether a message is genuine, so only a member of the
    /// conversation may get it.
    pub(super) fn prove(
        &self,
        checker: &dyn MessageChecker,
    ) -> Result<(ContentId, Vec<CaseMessage>), Failure> {
        let mut messages: Vec<CaseMessage> = Vec::new();
        for (place, one) in self.messages.iter().enumerate() {
            let refused = |detail| Failure::invalid_message(place, detail);
            let opening_key = SymmetricKey::from_random_bytes(&one.opening_key);
            let proven = checker.check(&one.fields, &one.tag, &one.plaintext, &opening_key);
            let received_at = i64::try_from(one.fields.received_at.as_secs()).ok();
            let Some(received_at) = received_at.filter(|_| proven) else {
                return Err(refused(
                    "The hub's tag does not prove that this account sent this message then.",
                ));
            };
            let message = read(&one.plaintext).ok();
            let Some((id, MessageContent::Text { text, reply_to })) =
                message.map(|message| (*message.id.as_bytes(), message.content))
            else {
                return Err(refused(
                    "Only a text message or an answer to a story can be reported.",
                ));
            };
            if messages.iter().any(|before| before.id == id) {
                return Err(refused("The report has this message twice."));
            }
            let (replies_to, replies_to_other, replies_to_story) = match reply_to {
                None => (None, false, false),
                Some(ReplyTo::Message(to)) if to.sender == self.sender => {
                    (Some(*to.id.as_bytes()), false, false)
                }
                Some(ReplyTo::Message(_)) => (None, true, false),
                Some(ReplyTo::Story(_)) => (None, false, true),
            };
            messages.push(CaseMessage {
                id,
                received_at,
                replies_to,
                replies_to_other,
                replies_to_story,
                text: text.into(),
            });
        }
        // The hub took them in this order. The sort keeps that of the report
        // within one second, which the hub cannot check.
        messages.sort_by_key(|message| message.received_at);
        let mut tags: Vec<_> = self.messages.iter().map(|one| one.tag).collect();
        tags.sort_unstable();
        let named = [&self.sender.as_bytes()[..], &self.group_id, &tags.concat()].concat();
        Ok((ContentId::of(&named), messages))
    }
}

/// Keeps `messages` with the case `case_id`, whose row the caller locked. A
/// case that a report joins has them already.
pub(super) async fn keep(
    conn: &mut PgConnection,
    case_id: [u8; 16],
    messages: &[CaseMessage],
) -> Result<(), Failure> {
    for (place, message) in (0_i16..).zip(messages) {
        sqlx::query(
            "INSERT INTO moderation.messages
                 (case_id, place, message_id, received_at, replies_to, replies_to_other,
                  replies_to_story, text)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8) ON CONFLICT DO NOTHING",
        )
        .bind(&case_id[..])
        .bind(place)
        .bind(&message.id[..])
        .bind(message.received_at)
        .bind(message.replies_to.as_ref().map(|id| &id[..]))
        .bind(message.replies_to_other)
        .bind(message.replies_to_story)
        .bind(&message.text)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// The messages of the case `case_id`, in the order in which the hub took
/// them. Empty once the hub dropped them.
pub(super) async fn of_case(
    conn: &mut PgConnection,
    case_id: [u8; 16],
) -> Result<Vec<CaseMessage>, Failure> {
    let rows = sqlx::query(
        "SELECT message_id, received_at, replies_to, replies_to_other,
                  replies_to_story, text
         FROM moderation.messages
         WHERE case_id = $1 ORDER BY place",
    )
    .bind(&case_id[..])
    .fetch_all(conn)
    .await?;
    rows.iter().map(case_message).collect()
}

fn case_message(row: &PgRow) -> Result<CaseMessage, Failure> {
    let replies_to: Option<Vec<u8>> = row.try_get("replies_to")?;
    Ok(CaseMessage {
        id: id16(row.try_get("message_id")?)?,
        received_at: row.try_get("received_at")?,
        replies_to: replies_to.map(id16).transpose()?,
        replies_to_other: row.try_get("replies_to_other")?,
        replies_to_story: row.try_get("replies_to_story")?,
        text: row.try_get("text")?,
    })
}

/// Drops the messages that `account` sent, in batches, each its own
/// transaction. Runs before the account is taken off its cases, which find
/// them. A report that names the account commits before the deletion does.
pub(super) async fn drop_of(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    loop {
        let dropped = sqlx::query(
            "DELETE FROM moderation.messages WHERE (case_id, place) IN (
                 SELECT m.case_id, m.place
                 FROM moderation.messages m JOIN moderation.cases c USING (case_id)
                 WHERE c.author = $1 ORDER BY m.case_id, m.place LIMIT $2)",
        )
        .bind(&account.as_bytes()[..])
        .bind(BATCH)
        .execute(pool)
        .await?;
        if dropped.rows_affected() < BATCH.unsigned_abs() {
            return Ok(());
        }
    }
}

/// Drops the messages that no decision needs any more, by the rule of
/// [`needed`](super::needed) for a story that ended: [`COMPLAINT_SECS`] after
/// the decision of their case, while no complaint against it is open.
pub(crate) async fn drop_unneeded(pool: &PgPool) -> Result<(), Failure> {
    sqlx::query(
        "DELETE FROM moderation.messages m USING moderation.decisions d
         WHERE d.case_id = m.case_id
           AND d.decided_at <= floor(extract(epoch FROM now()))::bigint - $1
           AND NOT EXISTS (SELECT FROM moderation.complaints k
                           WHERE k.case_id = m.case_id AND k.state = 'open')",
    )
    .bind(COMPLAINT_SECS)
    .execute(pool)
    .await?;
    Ok(())
}

/// Keeps the messages of the case `from` with the case `to` too. One that was
/// open has the same messages, but those of one second in the order of its own
/// report: it takes the order of `from`, whose places the moderator named.
pub(super) async fn copy(
    conn: &mut PgConnection,
    from: [u8; 16],
    to: [u8; 16],
) -> Result<(), Failure> {
    sqlx::query("DELETE FROM moderation.messages WHERE case_id = $1")
        .bind(&to[..])
        .execute(&mut *conn)
        .await?;
    sqlx::query(
        "INSERT INTO moderation.messages
             (case_id, place, message_id, received_at, replies_to, replies_to_other,
                  replies_to_story, text)
         SELECT $2, place, message_id, received_at, replies_to, replies_to_other,
                  replies_to_story, text
         FROM moderation.messages WHERE case_id = $1",
    )
    .bind(&from[..])
    .bind(&to[..])
    .execute(conn)
    .await?;
    Ok(())
}

/// Notes that the messages at `places` of the case `case_id` are at fault: the
/// latest of them says when the author sent what the case is about, which
/// decides what it counts for. Refuses, at `pointer`, a place where the hub
/// holds none. Does nothing for a decision that names none.
pub(super) async fn at_fault(
    conn: &mut PgConnection,
    case_id: [u8; 16],
    places: &[i16],
    pointer: &'static str,
) -> Result<(), Failure> {
    if places.is_empty() {
        return Ok(());
    }
    let (count, latest): (i64, Option<i64>) = sqlx::query_as(
        "SELECT count(*), max(received_at) FROM moderation.messages
         WHERE case_id = $1 AND place = ANY($2)",
    )
    .bind(&case_id[..])
    .bind(places)
    .fetch_one(&mut *conn)
    .await?;
    if usize::try_from(count).ok() != Some(places.len()) {
        return Err(Failure::invalid_decision(
            pointer,
            "The case has no message at one of these places, or the hub holds them no more.",
        ));
    }
    sqlx::query("UPDATE moderation.cases SET sent_at = $2 WHERE case_id = $1")
        .bind(&case_id[..])
        .bind(latest)
        .execute(conn)
        .await?;
    Ok(())
}

/// The messages that the warning of each of `case_ids` is about, by case id,
/// as far as the hub still holds them.
pub(super) async fn warned(
    conn: &mut PgConnection,
    case_ids: &[Vec<u8>],
) -> Result<HashMap<Vec<u8>, Vec<CaseMessage>>, Failure> {
    let rows = sqlx::query(
        "SELECT m.case_id, m.message_id, m.received_at, m.replies_to, m.replies_to_other,
                m.replies_to_story, m.text
         FROM moderation.messages m JOIN moderation.decisions d USING (case_id)
         WHERE m.case_id = ANY($1) AND m.place = ANY(d.messages) ORDER BY m.case_id, m.place",
    )
    .bind(case_ids)
    .fetch_all(conn)
    .await?;
    let mut warned: HashMap<Vec<u8>, Vec<CaseMessage>> = HashMap::new();
    for row in &rows {
        let of = warned.entry(row.try_get("case_id")?).or_default();
        of.push(case_message(row)?);
    }
    Ok(warned)
}
