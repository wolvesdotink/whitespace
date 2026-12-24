//! A part of a backup: up to 1 MiB of lines, sealed.

use core::fmt;

use ws_crypto::{SEAL_OVERHEAD, SymmetricKey};

use super::BACKUP_VERSION;
use crate::{
    AccountId, ContentId, Error, KeyId, UnixTime,
    codec::{Reader, Writer, narrow},
    limits::MAX_BACKUP_PART_SIZE,
    object::{read_extensions, write_extensions},
};

/// The associated data of the seal of a part.
const SEALED_FOR: &[u8] = b"whitespace/messaging/v1/backup-part";

/// The most plaintext of one part.
const MAX_PLAINTEXT: usize = MAX_BACKUP_PART_SIZE.saturating_sub(SEAL_OVERHEAD);

/// How a message of a backup got into its conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineState {
    /// The device received it. Code 1.
    Received,
    /// The device sent it, and the hub took it. Code 2.
    Sent,
    /// The device sent it, and the hub refused it. Code 3.
    Refused,
    /// The device sent it, and the conversation ended before the hub
    /// confirmed it. Code 4.
    Late,
}

/// What a report of a received message needs beside its line (messaging
/// section 12.2).
#[derive(Clone, PartialEq, Eq)]
pub struct BackupEvidence {
    /// The device that sent the message.
    pub sender_device: KeyId,
    /// The epoch it was encrypted in.
    pub epoch: u64,
    /// The key that opens its commitment.
    pub opening_key: [u8; 32],
    /// The tag of the hub.
    pub tag: [u8; 32],
}

/// A message of a conversation, as a backup keeps it.
#[derive(Clone, PartialEq, Eq)]
pub struct BackupLine {
    /// The MLS group id of the conversation.
    pub group_id: [u8; 32],
    /// The place of the message in the conversation on the device that wrote
    /// the backup. A higher one came later.
    pub place: u32,
    /// The account that sent it.
    pub sender: AccountId,
    /// When the hub received it, or for one that the device sent, when it was
    /// written.
    pub at: UnixTime,
    /// How it got there.
    pub state: LineState,
    /// The plaintext of messaging section 9.1, for
    /// [`message::read`](crate::message::read). This crate does not look into
    /// it here, so one that a version cannot read costs no other line.
    pub plaintext: Box<[u8]>,
    /// `None` if nobody can report it, such as one that the device sent.
    pub evidence: Option<BackupEvidence>,
}

impl fmt::Debug for BackupEvidence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BackupEvidence(..)")
    }
}

impl fmt::Debug for BackupLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BackupLine(..)")
    }
}

impl BackupLine {
    fn write(&self, w: &mut Writer) -> Result<(), Error> {
        w.bytes(&self.group_id);
        w.u32(self.place);
        w.bytes(self.sender.as_bytes());
        w.u64(self.at.as_secs());
        w.u8(match self.state {
            LineState::Received => 1,
            LineState::Sent => 2,
            LineState::Refused => 3,
            LineState::Late => 4,
        });
        w.u32(narrow(self.plaintext.len())?);
        w.bytes(&self.plaintext);
        match &self.evidence {
            None => w.u8(0),
            Some(evidence) => {
                w.u8(1);
                w.bytes(evidence.sender_device.as_bytes());
                w.u64(evidence.epoch);
                w.bytes(&evidence.opening_key);
                w.bytes(&evidence.tag);
            }
        }
        write_extensions(&[], w)
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, Error> {
        let group_id = r.array()?;
        let place = r.u32()?;
        let sender = AccountId::from_bytes(r.array()?);
        let at = UnixTime::from_secs(r.u64()?);
        let state = match r.u8()? {
            1 => LineState::Received,
            2 => LineState::Sent,
            3 => LineState::Refused,
            4 => LineState::Late,
            _ => return Err(Error::Malformed),
        };
        let len = usize::try_from(r.u32()?).map_err(|_| Error::Malformed)?;
        let plaintext = r.bytes(len)?.into();
        let evidence = match r.u8()? {
            0 => None,
            1 => Some(BackupEvidence {
                sender_device: KeyId::from_bytes(r.array()?),
                epoch: r.u64()?,
                opening_key: r.array()?,
                tag: r.array()?,
            }),
            _ => return Err(Error::Malformed),
        };
        read_extensions(r)?;
        Ok(Self {
            group_id,
            place,
            sender,
            at,
            state,
            plaintext,
            evidence,
        })
    }
}

/// Where a part of a backup is and how to open it, as an index lists it.
/// Whoever has it can read the lines, so `Debug` shows nothing.
pub struct BackupPart {
    object: ContentId,
    key: SymmetricKey,
    size: u32,
}

impl BackupPart {
    /// The part whose sealed bytes have the content id `object` and the
    /// length `size`.
    ///
    /// # Errors
    ///
    /// [`Error::OverLimit`] above [`MAX_BACKUP_PART_SIZE`].
    pub fn new(object: ContentId, key: SymmetricKey, size: u32) -> Result<Self, Error> {
        if !usize::try_from(size).is_ok_and(|size| size <= MAX_BACKUP_PART_SIZE) {
            return Err(Error::OverLimit);
        }
        Ok(Self { object, key, size })
    }

    /// The content id of the sealed bytes.
    pub fn object(&self) -> ContentId {
        self.object
    }

    /// The key of the seal.
    pub fn key(&self) -> &SymmetricKey {
        &self.key
    }

    /// The length of the sealed bytes.
    pub fn size(&self) -> u32 {
        self.size
    }

    /// The lines in `sealed`, as the hub served it.
    ///
    /// # Errors
    ///
    /// [`Error::HashMismatch`] for other bytes than the index names. Then a
    /// fault of the device that wrote them: [`Error::Malformed`] for a seal
    /// that the key does not open or lines that break the format,
    /// [`Error::UnknownVersion`] and [`Error::UnknownCriticalExtension`].
    pub fn open(&self, sealed: &[u8]) -> Result<Vec<BackupLine>, Error> {
        if ContentId::of(sealed) != self.object {
            return Err(Error::HashMismatch);
        }
        let plaintext = self.key.open(sealed, SEALED_FOR);
        let plaintext = plaintext.map_err(|_| Error::Malformed)?;
        let mut r = Reader::new(&plaintext);
        if r.u8()? != BACKUP_VERSION {
            return Err(Error::UnknownVersion);
        }
        let mut lines = Vec::new();
        while !r.remaining().is_empty() {
            lines.push(BackupLine::read(&mut r)?);
        }
        Ok(lines)
    }

    pub(super) fn write(&self, w: &mut Writer) {
        self.object.write(w);
        w.bytes(self.key.export_bytes());
        w.u32(self.size);
    }

    pub(super) fn read(r: &mut Reader<'_>) -> Result<Self, Error> {
        let object = ContentId::read(r)?;
        let key = SymmetricKey::from_random_bytes(&r.array()?);
        Self::new(object, key, r.u32()?)
    }
}

impl fmt::Debug for BackupPart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BackupPart(..)")
    }
}

/// Seals as many of `lines`, from the first on, as one part holds. Returns
/// the part, its sealed bytes and how many lines are in it.
///
/// # Errors
///
/// [`Error::Malformed`] without a line, [`Error::OverLimit`] if the first one
/// alone is too long, and [`Error::Signing`] if the random source fails.
pub fn seal_backup_part(lines: &[BackupLine]) -> Result<(BackupPart, Vec<u8>, usize), Error> {
    if lines.is_empty() {
        return Err(Error::Malformed);
    }
    let mut plaintext = vec![BACKUP_VERSION];
    let mut taken = 0usize;
    for line in lines {
        let mut w = Writer::new();
        line.write(&mut w)?;
        let line = w.into_vec();
        if plaintext.len().saturating_add(line.len()) > MAX_PLAINTEXT {
            break;
        }
        plaintext.extend_from_slice(&line);
        taken = taken.saturating_add(1);
    }
    if taken == 0 {
        return Err(Error::OverLimit);
    }
    let key = SymmetricKey::generate().map_err(|_| Error::Signing)?;
    let sealed = key
        .seal(&plaintext, SEALED_FOR)
        .map_err(|_| Error::Signing)?;
    let part = BackupPart::new(ContentId::of(&sealed), key, narrow(sealed.len())?)?;
    Ok((part, sealed, taken))
}
