//! The messages of a conversation that a case is about.

use std::collections::HashMap;
use std::fmt;

use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgPool, Row};
use ws_core::{MessageAttachments, MessageChecker};
use ws_crypto::SymmetricKey;
use ws_protocol::message::{ATTACHMENT_SEAL_BYTES, Attachment, MessageContent, ReplyTo, read};
use ws_protocol::{AccountId, ContentId, MediaType, TaggedFields};

use super::cases::COMPLAINT_SECS;
use super::{BATCH, id16};
use crate::error::Failure;

/// The columns of a message, as [`case_message`] reads them.
macro_rules! columns {
    () => {
        "message_id, received_at, replies_to, replies_to_other, replies_to_story, text,
         photo_type, photo, photo_key, photo_size"
    };
}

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
    /// The text, or the caption of the photo, which can be empty.
    pub(crate) text: String,
    pub(crate) photo: Option<CasePhoto>,
}

/// Leaves the text out: it is for a moderator alone.
impl fmt::Debug for CaseMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CaseMessage(..)")
    }
}

/// The photo of a reported message.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct CasePhoto {
    /// An image type, as the sender said.
    pub(crate) media_type: MediaType,
    /// `None` when the sender uploaded no such bytes to the hub.
    pub(crate) held: Option<HeldPhoto>,
}

/// Where the hub holds the bytes of a reported photo, and what opens them.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct HeldPhoto {
    /// The content id of the sealed bytes.
    pub(crate) object: ContentId,
    key: [u8; 32],
    size: u64,
}

impl HeldPhoto {
    /// The size of the sealed bytes.
    pub(crate) fn sealed_size(&self) -> u64 {
        self.size.saturating_add(ATTACHMENT_SEAL_BYTES)
    }

    /// The photo in `sealed`, or `None` if its sender named another key or
    /// size than those of the bytes they uploaded, or sent as `media_type` an
    /// AVIF in another form than our apps write. No app opens such a one either,
    /// and nobody has read it before the moderator's decoder would.
    pub(crate) fn open(&self, sealed: &[u8], media_type: MediaType) -> Option<Vec<u8>> {
        let key = SymmetricKey::from_random_bytes(&self.key);
        let of = Attachment::new(self.object, key, self.size, media_type, Vec::new());
        let photo = of.ok()?.open(sealed).ok()?;
        (media_type != MediaType::Avif || ws_avif::is_photo(&photo)).then_some(photo)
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
            let of = message.and_then(|message| {
                let (text, reply_to, photo) = match message.content {
                    MessageContent::Text { text, reply_to } => (text, reply_to, None),
                    MessageContent::Attachment {
                        attachment,
                        caption,
                    } if attachment.media_type().is_image() => {
                        (caption, None, Some(case_photo(&attachment)))
                    }
                    _ => return None,
                };
                Some((*message.id.as_bytes(), text, reply_to, photo))
            });
            let Some((id, text, reply_to, photo)) = of else {
                return Err(refused(
                    "Only a message with a text or a photo can be reported.",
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
                photo,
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

fn case_photo(attachment: &Attachment) -> CasePhoto {
    CasePhoto {
        media_type: attachment.media_type(),
        held: Some(HeldPhoto {
            object: attachment.object(),
            key: *attachment.key().export_bytes(),
            size: attachment.size(),
        }),
    }
}

/// Leaves of the photos of `messages` only those that `sender` uploaded: a
/// changed app can name the bytes of somebody else, which the hub would keep
/// for the case and could delist.
pub(super) async fn leave_foreign_photos(
    conn: &mut PgConnection,
    attachments: Option<&dyn MessageAttachments>,
    sender: &AccountId,
    messages: &mut [CaseMessage],
) -> Result<(), Failure> {
    let photos = messages.iter().filter_map(|message| message.photo.as_ref());
    let named: Vec<ContentId> = photos
        .filter_map(|photo| photo.held.as_ref())
        .map(|held| held.object)
        .collect();
    if named.is_empty() {
        return Ok(());
    }
    let attachments = attachments.ok_or(Failure::Internal("the app has no attachments"))?;
    let uploaded = attachments.uploaded_by(conn, sender, &named).await?;
    for photo in messages
        .iter_mut()
        .filter_map(|message| message.photo.as_mut())
    {
        photo.held.take_if(|held| !uploaded.contains(&held.object));
    }
    Ok(())
}

/// Keeps `messages` with the case `case_id`, whose row the caller locked. A
/// case that a report joins has them already.
pub(super) async fn keep(
    conn: &mut PgConnection,
    case_id: [u8; 16],
    messages: &[CaseMessage],
) -> Result<(), Failure> {
    for (place, message) in (0_i16..).zip(messages) {
        let photo = message.photo.as_ref();
        let held = photo.and_then(|photo| photo.held.as_ref());
        let size = held.map(|held| i64::try_from(held.size)).transpose();
        sqlx::query(concat!(
            "INSERT INTO moderation.messages (case_id, place, ",
            columns!(),
            ") VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12) ON CONFLICT DO NOTHING",
        ))
        .bind(&case_id[..])
        .bind(place)
        .bind(&message.id[..])
        .bind(message.received_at)
        .bind(message.replies_to.as_ref().map(|id| &id[..]))
        .bind(message.replies_to_other)
        .bind(message.replies_to_story)
        .bind(&message.text)
        .bind(photo.map(|photo| i32::from(photo.media_type.code())))
        .bind(held.map(|held| held.object.to_bytes().to_vec()))
        .bind(held.map(|held| &held.key[..]))
        .bind(size.map_err(|_| Failure::Internal("a photo of no size"))?)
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
    let rows = sqlx::query(concat!(
        "SELECT ",
        columns!(),
        " FROM moderation.messages WHERE case_id = $1 ORDER BY place",
    ))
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
        photo: photo_of(row)?,
    })
}

fn photo_of(row: &PgRow) -> Result<Option<CasePhoto>, Failure> {
    let inconsistent = || Failure::Internal("a stored photo is inconsistent");
    let Some(code) = row.try_get::<Option<i32>, _>("photo_type")? else {
        return Ok(None);
    };
    let media_type = u16::try_from(code).ok().map(MediaType::from_code);
    let object: Option<Vec<u8>> = row.try_get("photo")?;
    let held = object.map(|object| {
        let key: Vec<u8> = row.try_get("photo_key")?;
        let size: i64 = row.try_get("photo_size")?;
        Ok::<_, Failure>(HeldPhoto {
            object: ContentId::from_bytes(&object).map_err(|_| inconsistent())?,
            key: key.try_into().map_err(|_| inconsistent())?,
            size: u64::try_from(size).map_err(|_| inconsistent())?,
        })
    });
    Ok(Some(CasePhoto {
        media_type: media_type.and_then(Result::ok).ok_or_else(inconsistent)?,
        held: held.transpose()?,
    }))
}

/// Those of `ids` that a case needs as the photo of a reported message, for
/// the hub's own storage, which deletes none of them. A plain read.
pub(crate) async fn photos_needed(
    conn: &mut PgConnection,
    ids: &[ContentId],
) -> Result<Vec<ContentId>, sqlx::Error> {
    let keys: Vec<Vec<u8>> = ids.iter().map(|id| id.to_bytes().to_vec()).collect();
    let needed: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT photo FROM moderation.messages WHERE photo = ANY($1)")
            .bind(&keys)
            .fetch_all(conn)
            .await?;
    let named = ids.iter().zip(&keys);
    Ok(named
        .filter(|(_, key)| needed.contains(key))
        .map(|(id, _)| *id)
        .collect())
}

/// Puts the photos of the messages at `places` of the case `case_id` on the
/// hub's delist list, before the case row (step 4 of the module docs). Returns
/// whether it listed any.
pub(super) async fn delist(
    conn: &mut PgConnection,
    attachments: Option<&dyn MessageAttachments>,
    case_id: [u8; 16],
    places: &[i16],
) -> Result<bool, Failure> {
    let photos: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT photo FROM moderation.messages
         WHERE case_id = $1 AND place = ANY($2) AND photo IS NOT NULL",
    )
    .bind(&case_id[..])
    .bind(places)
    .fetch_all(&mut *conn)
    .await?;
    let ids = photos.iter().map(|photo| ContentId::from_bytes(photo));
    let ids: Vec<ContentId> = ids
        .collect::<Result<_, _>>()
        .map_err(|_| Failure::Internal("a stored photo is inconsistent"))?;
    if ids.is_empty() {
        return Ok(false);
    }
    let attachments = attachments.ok_or(Failure::Internal("the app has no attachments"))?;
    attachments.delist(conn, &ids).await?;
    Ok(true)
}

/// The refusal, at `pointer`, of a warning that delists and found no photo.
pub(super) fn nothing_to_delist(pointer: &'static str) -> Failure {
    Failure::invalid_decision(
        pointer,
        "None of these messages has a photo that the hub holds.",
    )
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
    sqlx::query(concat!(
        "INSERT INTO moderation.messages (case_id, place, ",
        columns!(),
        ") SELECT $2, place, ",
        columns!(),
        " FROM moderation.messages WHERE case_id = $1",
    ))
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
    let rows = sqlx::query(concat!(
        "SELECT case_id, ",
        columns!(),
        " FROM moderation.messages m
         WHERE case_id = ANY($1)
           AND place = ANY((SELECT messages FROM moderation.decisions d
                            WHERE d.case_id = m.case_id)::smallint[])
         ORDER BY case_id, place",
    ))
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

#[cfg(test)]
mod tests {
    use ws_protocol::message::seal_attachment;

    use super::*;

    #[test]
    fn a_moderator_gets_an_avif_only_in_the_form_that_our_apps_write() {
        let stream = include_bytes!("../../../../ws-imaging/tests/fixtures/still-720x108.obu");
        let avif = ws_avif::file(stream, 720, 108, &[]).unwrap();
        let opened = |photo: &[u8], media_type| {
            let (key, sealed) = seal_attachment(photo).unwrap();
            let held = HeldPhoto {
                object: ContentId::of(&sealed),
                key: *key.export_bytes(),
                size: photo.len() as u64,
            };
            held.open(&sealed, media_type).is_some()
        };
        let longer = [&avif[..], &[0]].concat();
        assert!(opened(&avif, MediaType::Avif));
        assert!(!opened(&longer, MediaType::Avif));
        assert!(opened(&longer, MediaType::Jpeg));
    }
}
