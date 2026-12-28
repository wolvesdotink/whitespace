//! What a backup says: its lines and its index, in JSON as
//! `packages/crypto` keeps them.

use serde::{Deserialize, Serialize};
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
use wasm_bindgen::prelude::wasm_bindgen;
use ws_crypto::SymmetricKey;
use ws_protocol::backup::{
    BackupConversation, BackupEvidence, BackupIndex, BackupLine, BackupMembers, BackupPart,
    LineState, seal_backup_part,
};
use ws_protocol::message::{Message, MessageContent, MessageId, evidence, read};
use ws_protocol::{AccountId, ContentId, KeyId};

use super::{Messenger, Photo, Proof, Reply, all_accounts, at, decode, id, said};
use crate::encoding::hex;
use crate::error::{ErrorCode, Result};

#[cfg_attr(feature = "uniffi", uniffi::export)]
#[cfg_attr(all(target_arch = "wasm32", target_os = "unknown"), wasm_bindgen)]
impl Messenger {
    /// Seals as many of `lines`, from the first on, as one part of a backup
    /// holds: a JSON list of `MessageLine` with its `conversation` and its
    /// `place` in it. Returns how many it took, 4 bytes with the high one
    /// first, then the key of the part, 32 bytes, and then what to upload.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for a line that no backup
    /// holds (messaging section 11.1) and for an empty list, and
    /// [`OverLimit`](ErrorCode::OverLimit) if the first line alone is too long.
    #[cfg_attr(
        all(target_arch = "wasm32", target_os = "unknown"),
        wasm_bindgen(js_name = "sealLines")
    )]
    pub fn seal_lines(&self, lines: &str) -> Result<Vec<u8>> {
        let lines: Vec<Line> = parse(lines)?;
        let lines: Result<Vec<_>> = lines.iter().map(Line::write).collect();
        let lines = lines?;
        if lines.is_empty() {
            return Err(ErrorCode::InvalidInput.into());
        }
        let (part, sealed, taken) = seal_backup_part(&lines)?;
        let taken = u32::try_from(taken).map_err(|_| ErrorCode::OverLimit)?;
        Ok([&taken.to_be_bytes()[..], part.key().export_bytes(), &sealed].concat())
    }

    /// The lines in the sealed bytes of `part`, one of the parts of
    /// [`read_index`](Self::read_index), in the form of
    /// [`seal_lines`](Self::seal_lines). A message that this version cannot
    /// show has no text, and no id either if it cannot read it at all.
    ///
    /// # Errors
    ///
    /// [`HashMismatch`](ErrorCode::HashMismatch) for other bytes than the
    /// index names, and the errors of messaging section 11.4.
    #[cfg_attr(
        all(target_arch = "wasm32", target_os = "unknown"),
        wasm_bindgen(js_name = "openLines")
    )]
    pub fn open_lines(&self, part: &str, sealed: &[u8]) -> Result<String> {
        let lines = parse::<Part>(part)?.read()?.open(sealed)?;
        write(&lines.iter().map(Line::read).collect::<Vec<_>>())
    }

    /// The payload of the index of a backup, for
    /// [`Session::seal_backup`](crate::Session::seal_backup): JSON with the
    /// `account`, `written_at`, `conversations` and `parts`. A conversation is
    /// its `id`, either the account it is `with` or a `group` with a `name` and
    /// the `others`, and the group that it `replaces` if the device shows both
    /// as one. A group can have a `founder` and a `thread`. A part is a
    /// `content_id`, a `key` and a `size`.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput),
    /// [`Malformed`](ErrorCode::Malformed) for a conversation named twice and
    /// a name that no group can have, and [`OverLimit`](ErrorCode::OverLimit)
    /// for more than one index holds.
    #[cfg_attr(
        all(target_arch = "wasm32", target_os = "unknown"),
        wasm_bindgen(js_name = "writeIndex")
    )]
    pub fn write_index(&self, index: &str) -> Result<Vec<u8>> {
        let index: Index = parse(index)?;
        let conversations: Result<_> = index.conversations.iter().map(Chat::write).collect();
        let parts: Result<_> = index.parts.iter().map(Part::read).collect();
        let account = AccountId::from_bytes(id(&index.account)?);
        let index = BackupIndex::new(account, at(index.written_at), conversations?, parts?)?;
        Ok(index.to_payload_bytes()?)
    }

    /// What [`write_index`](Self::write_index) made the payload of, for one
    /// that [`RootKey::open_backup`](crate::RootKey::open_backup) verified:
    /// this does not check it again.
    ///
    /// # Errors
    ///
    /// The payload errors of messaging section 11.3.
    #[cfg_attr(
        all(target_arch = "wasm32", target_os = "unknown"),
        wasm_bindgen(js_name = "readIndex")
    )]
    pub fn read_index(&self, payload: &[u8]) -> Result<String> {
        let index = BackupIndex::from_payload_bytes(payload)?;
        write(&Index {
            account: hex(index.account().as_bytes()),
            written_at: index.written_at().as_secs(),
            conversations: index.conversations().iter().map(Chat::read).collect(),
            parts: index.parts().iter().map(Part::of).collect(),
        })
    }
}

fn parse<'a, T: Deserialize<'a>>(json: &'a str) -> Result<T> {
    serde_json::from_str(json).map_err(|_| ErrorCode::InvalidInput.into())
}

fn write<T: Serialize>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|_| ErrorCode::Unexpected.into())
}

/// A message of a conversation: `MessageLine`, with where it stands.
#[derive(Deserialize, Serialize)]
struct Line {
    conversation: String,
    place: u32,
    kind: Kind,
    id: Option<String>,
    account: String,
    at: u64,
    text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    photo: Option<Photo>,
    #[serde(rename = "replyTo")]
    reply_to: Option<Reply>,
    evidence: Option<Proof>,
    state: State,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Message,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum State {
    Received,
    Sent,
    Refused,
    Late,
}

impl Line {
    fn write(&self) -> Result<BackupLine> {
        let kept = self.evidence.as_ref();
        let plaintext = match kept.and_then(|proof| proof.plaintext.as_ref()) {
            Some(plaintext) => decode(plaintext)?,
            None => self.message()?.to_plaintext()?,
        };
        let evidence = kept.map(|proof| {
            Ok::<_, crate::ClientError>(BackupEvidence {
                sender_device: KeyId::from_bytes(id(&proof.device)?),
                epoch: proof.epoch,
                opening_key: id(&proof.opening_key)?,
                tag: id(&proof.tag)?,
            })
        });
        Ok(BackupLine {
            group_id: id(&self.conversation)?,
            place: self.place,
            sender: AccountId::from_bytes(id(&self.account)?),
            at: at(self.at),
            state: match self.state {
                State::Received => LineState::Received,
                State::Sent => LineState::Sent,
                State::Refused => LineState::Refused,
                State::Late => LineState::Late,
            },
            plaintext: plaintext.into(),
            evidence: evidence.transpose()?,
        })
    }

    fn message(&self) -> Result<Message> {
        let name = self.id.as_ref().ok_or(ErrorCode::InvalidInput)?;
        let text = self.text.as_deref().ok_or(ErrorCode::InvalidInput)?.into();
        let content = match &self.photo {
            Some(photo) if photo.locations.is_empty() => {
                return Err(ErrorCode::InvalidInput.into());
            }
            Some(photo) => MessageContent::Attachment {
                attachment: photo.attachment()?,
                caption: text,
            },
            None => MessageContent::Text {
                text,
                reply_to: self.reply_to.as_ref().map(Reply::read).transpose()?,
            },
        };
        Ok(Message {
            id: MessageId::from_bytes(id(name)?),
            content,
        })
    }

    fn read(line: &BackupLine) -> Self {
        let message = read(&line.plaintext).ok();
        let shown = message
            .as_ref()
            .and_then(|message| Some((message, said(&message.content)?)));
        let kept = line.evidence.as_ref().zip(shown.as_ref());
        let proof = kept.and_then(|(kept, (message, _))| {
            let data = [&line.plaintext[..], &kept.opening_key].concat();
            let evidence = evidence(kept.epoch, &data, message)?;
            Some(Proof::of(&evidence, &kept.sender_device, &kept.tag))
        });
        let name = message.as_ref().map(|message| hex(message.id.as_bytes()));
        let (text, photo, reply_to) = match shown {
            Some((_, (text, photo, reply_to))) => (Some(text.to_owned()), photo, reply_to),
            None => (None, None, None),
        };
        Self {
            conversation: hex(&line.group_id),
            place: line.place,
            kind: Kind::Message,
            id: name,
            account: hex(line.sender.as_bytes()),
            at: line.at.as_secs(),
            text,
            photo,
            reply_to,
            evidence: proof,
            state: match line.state {
                LineState::Received => State::Received,
                LineState::Sent => State::Sent,
                LineState::Refused => State::Refused,
                LineState::Late => State::Late,
            },
        }
    }
}

#[derive(Deserialize, Serialize)]
struct Index {
    account: String,
    written_at: u64,
    conversations: Vec<Chat>,
    parts: Vec<Part>,
}

/// One of `with` and `group` is there, as in `Conversation`.
#[derive(Deserialize, Serialize)]
struct Chat {
    id: String,
    with: Option<String>,
    group: Option<Members>,
    #[serde(skip_serializing_if = "Option::is_none")]
    replaces: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct Members {
    name: Option<String>,
    others: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    founder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thread: Option<String>,
}

/// The bytes that `text` names, if it is there.
fn optional<const N: usize>(text: Option<&str>) -> Result<Option<[u8; N]>> {
    text.map(id).transpose()
}

impl Chat {
    fn write(&self) -> Result<BackupConversation> {
        let members = match (&self.with, &self.group) {
            (Some(with), None) => BackupMembers::Direct(AccountId::from_bytes(id(with)?)),
            (None, Some(group)) => BackupMembers::Group {
                name: group.name.as_deref().map(Into::into),
                others: all_accounts(&group.others)?,
                founder: optional(group.founder.as_deref())?.map(AccountId::from_bytes),
                thread: optional(group.thread.as_deref())?,
            },
            _ => return Err(ErrorCode::InvalidInput.into()),
        };
        Ok(BackupConversation {
            group_id: id(&self.id)?,
            members,
            replaces: optional(self.replaces.as_deref())?,
        })
    }

    fn read(conversation: &BackupConversation) -> Self {
        let (with, group) = match &conversation.members {
            BackupMembers::Direct(with) => (Some(hex(with.as_bytes())), None),
            BackupMembers::Group {
                name,
                others,
                founder,
                thread,
            } => {
                let group = Members {
                    name: name.as_deref().map(Into::into),
                    others: others.iter().map(|one| hex(one.as_bytes())).collect(),
                    founder: founder.map(|one| hex(one.as_bytes())),
                    thread: thread.map(|request| hex(&request)),
                };
                (None, Some(group))
            }
        };
        Self {
            id: hex(&conversation.group_id),
            with,
            group,
            replaces: conversation.replaces.map(|replaced| hex(&replaced)),
        }
    }
}

/// Where a part is and how to open it.
#[derive(Deserialize, Serialize)]
struct Part {
    content_id: String,
    key: String,
    size: u32,
}

impl Part {
    fn of(part: &BackupPart) -> Self {
        Self {
            content_id: part.object().to_text(),
            key: hex(part.key().export_bytes()),
            size: part.size(),
        }
    }

    fn read(&self) -> Result<BackupPart> {
        let object = ContentId::from_text(&self.content_id).map_err(|_| ErrorCode::InvalidInput)?;
        let key = SymmetricKey::from_random_bytes(&id(&self.key)?);
        Ok(BackupPart::new(object, key, self.size)?)
    }
}
