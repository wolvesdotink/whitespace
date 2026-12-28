//! The backup of a device's messages: sections 11.3 and 11.4 of
//! `docs/protocol/messaging.md`.
//!
//! The lines of the conversations lie in parts, each sealed under a random
//! key of its own. A [`BackupIndex`] lists the conversations and the parts
//! with their keys. The device signs it and seals it to the backup key of
//! the account, so only the recovery phrase opens it.

use core::fmt;

use ws_crypto::{
    ContentHash, DecapsulationKey, EncapsulationKey, KemCiphertext, SharedSecret, SigningKey,
    SymmetricKey, VerifyingKey, derive_key,
};

use crate::{
    AccountId, Error, UnixTime,
    codec::{Reader, Writer, narrow},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    identity::BACKUP_KEY_ALGORITHM,
    ids::check_not_future,
    limits::MAX_SEALED_BACKUP_INDEX_LEN,
    message::read_name,
    object::{Extension, read_extensions, write_extensions},
};

mod part;

pub use part::{BackupEvidence, BackupLine, BackupPart, LineState, seal_backup_part};

/// The version of an index, of its seal and of a part that this crate reads
/// and writes.
pub const BACKUP_VERSION: u8 = 1;

/// The magic at the start of a sealed index.
pub const BACKUP_INDEX_MAGIC: [u8; 4] = *b"wsbi";

/// The context of the key derivation that turns the KEM shared secret and
/// the open part of a sealed index into the key that seals the rest.
pub const BACKUP_INDEX_CONTEXT: &str = "whitespace/messaging/v1/backup-index";

/// Length of an encoded ML-KEM-1024 ciphertext, tag byte included.
const CIPHERTEXT_LEN: usize = BACKUP_KEY_ALGORITHM.ciphertext_len();

/// Length of what comes before the sealed bytes: magic, version, hash of the
/// backup key and KEM ciphertext.
const OPEN_LEN: usize = 4 + 1 + 32 + CIPHERTEXT_LEN;

/// `ws-crypto` tag byte of an ML-KEM-1024 ciphertext.
const ML_KEM_1024_CIPHERTEXT_TAG: u8 = 0x22;

/// The kinds of a conversation in an index.
const DIRECT: u8 = 0;
const GROUP: u8 = 1;

/// The types of the extensions of a conversation. A reader that does not know
/// them skips them.
const REPLACES: u16 = 1;
const FOUNDER: u16 = 3;
const THREAD: u16 = 5;

/// A conversation that a backup holds lines of, or that stands between two
/// of those.
#[derive(Clone, PartialEq, Eq)]
pub struct BackupConversation {
    /// The MLS group id.
    pub group_id: [u8; 32],
    /// Who is in it, as the device last knew.
    pub members: BackupMembers,
    /// The group whose place this one took (messaging section 8.10), if the
    /// device showed the lines of both as one conversation.
    pub replaces: Option<[u8; 32]>,
}

/// What kind of conversation it is, and who is in it beside the account.
#[derive(Clone, PartialEq, Eq)]
pub enum BackupMembers {
    /// A direct chat with this account.
    Direct(AccountId),
    /// A group. It stays one with a single other account left in it.
    Group {
        /// Its name, by the rules of
        /// [`MessageContent::GroupName`](crate::message::MessageContent::GroupName).
        name: Option<Box<str>>,
        /// The other accounts. At most 255.
        others: Vec<AccountId>,
        /// Who leads it, if the device knew somebody. The hub decides what
        /// goes through, and whom it names with a welcome counts.
        founder: Option<AccountId>,
        /// The request to work together that its messages are about.
        thread: Option<[u8; 16]>,
    },
}

impl fmt::Debug for BackupConversation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BackupConversation(..)")
    }
}

impl fmt::Debug for BackupMembers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BackupMembers(..)")
    }
}

impl BackupConversation {
    fn write(&self, w: &mut Writer) -> Result<(), Error> {
        w.bytes(&self.group_id);
        self.members.write(w)?;
        let (founder, thread) = match &self.members {
            BackupMembers::Group {
                founder, thread, ..
            } => (founder.as_ref(), thread.as_ref()),
            BackupMembers::Direct(_) => (None, None),
        };
        let list = [
            (REPLACES, self.replaces.as_ref().map(<[u8; 32]>::as_slice)),
            (FOUNDER, founder.map(|one| one.as_bytes().as_slice())),
            (THREAD, thread.map(<[u8; 16]>::as_slice)),
        ];
        let list: Vec<_> = list
            .into_iter()
            .filter_map(|(kind, value)| Some(Extension::of_known_type(kind, value?)))
            .collect();
        write_extensions(&list, w)
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, Error> {
        let group_id = r.array()?;
        let mut members = BackupMembers::read(r)?;
        let list = read_extensions(r)?;
        let replaces = stated(&list, REPLACES)?;
        let leads = stated(&list, FOUNDER)?.map(AccountId::from_bytes);
        let request = stated(&list, THREAD)?;
        // Nobody leads a direct chat, and it is about no request.
        if let BackupMembers::Group {
            founder, thread, ..
        } = &mut members
        {
            (*founder, *thread) = (leads, request);
        }
        Ok(Self {
            group_id,
            members,
            replaces,
        })
    }
}

/// The value of the extension of type `kind`, if `list` has one.
fn stated<const N: usize>(list: &[Extension], kind: u16) -> Result<Option<[u8; N]>, Error> {
    list.iter()
        .find(|extension| extension.kind() == kind)
        .map(|extension| extension.value().try_into().map_err(|_| Error::Malformed))
        .transpose()
}

impl BackupMembers {
    /// Writes the fields. What the extensions say comes after them.
    fn write(&self, w: &mut Writer) -> Result<(), Error> {
        match self {
            Self::Direct(other) => {
                w.u8(DIRECT);
                w.bytes(other.as_bytes());
            }
            Self::Group { name, others, .. } => {
                w.u8(GROUP);
                let name = name.as_deref().unwrap_or_default();
                w.u16(narrow(name.len())?);
                w.bytes(name.as_bytes());
                w.u8(narrow(others.len())?);
                for other in others {
                    w.bytes(other.as_bytes());
                }
            }
        }
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, Error> {
        match r.u8()? {
            DIRECT => Ok(Self::Direct(AccountId::from_bytes(r.array()?))),
            GROUP => {
                let len = usize::from(r.u16()?);
                let name = r.bytes(len)?;
                let name = (len > 0).then(|| read_name(name)).transpose()?;
                let mut others = Vec::new();
                for _ in 0..r.u8()? {
                    others.push(AccountId::from_bytes(r.array()?));
                }
                Ok(Self::Group {
                    name,
                    others,
                    founder: None,
                    thread: None,
                })
            }
            _ => Err(Error::Malformed),
        }
    }
}

/// What one device backed up: its conversations, and where their lines are.
///
/// Whoever has it can read every part, so `Debug` shows nothing.
pub struct BackupIndex {
    account: AccountId,
    written_at: UnixTime,
    conversations: Vec<BackupConversation>,
    parts: Vec<BackupPart>,
}

/// An index that has not been verified.
pub type SignedBackupIndex = Signed<BackupIndex>;

/// An index whose signature and account have been verified.
pub type VerifiedBackupIndex = Verified<BackupIndex>;

impl BackupIndex {
    /// The index that a device of `account` writes at `written_at`, by its
    /// own clock.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for a conversation named twice, and for a name
    /// that no group can have.
    pub fn new(
        account: AccountId,
        written_at: UnixTime,
        mut conversations: Vec<BackupConversation>,
        parts: Vec<BackupPart>,
    ) -> Result<Self, Error> {
        conversations.sort_unstable_by_key(|conversation| conversation.group_id);
        if conversations
            .array_windows()
            .any(|[a, b]| a.group_id == b.group_id)
        {
            return Err(Error::Malformed);
        }
        for conversation in &conversations {
            if let BackupMembers::Group {
                name: Some(name), ..
            } = &conversation.members
            {
                read_name(name.as_bytes())?;
            }
        }
        Ok(Self {
            account,
            written_at,
            conversations,
            parts,
        })
    }

    /// Reads the bytes that [`to_payload_bytes`](Self::to_payload_bytes)
    /// gave, for the side that signs them. They prove nothing.
    ///
    /// # Errors
    ///
    /// The payload errors, as [`verify`](SignedBackupIndex::verify) has them.
    pub fn from_payload_bytes(bytes: &[u8]) -> Result<Self, Error> {
        Self::read_payload(bytes)
    }

    /// The unsigned payload bytes, as they appear inside the envelope.
    ///
    /// # Errors
    ///
    /// [`Error::OverLimit`] for more conversations and parts than one index
    /// holds.
    pub fn to_payload_bytes(&self) -> Result<Vec<u8>, Error> {
        envelope::payload_bytes(self)
    }

    /// The account whose messages these are.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// When the device wrote the index, by its clock.
    pub fn written_at(&self) -> UnixTime {
        self.written_at
    }

    /// The conversations, by group id.
    pub fn conversations(&self) -> &[BackupConversation] {
        &self.conversations
    }

    /// The parts, in the order of the writer.
    pub fn parts(&self) -> &[BackupPart] {
        &self.parts
    }

    /// Signs the index with the key of the device that wrote it.
    ///
    /// # Errors
    ///
    /// [`Error::OverLimit`] for more conversations and parts than one index
    /// holds, [`Error::UnsupportedAlgorithm`] if `device_key` is not
    /// ML-DSA-65, and [`Error::Signing`] if signing fails.
    pub fn sign(&self, device_key: &SigningKey) -> Result<SignedBackupIndex, Error> {
        envelope::sign(self, device_key)
    }
}

impl fmt::Debug for BackupIndex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BackupIndex(..)")
    }
}

impl Sealed for BackupIndex {}

impl Codec for BackupIndex {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(BACKUP_VERSION);
        w.bytes(self.account.as_bytes());
        w.u64(self.written_at.as_secs());
        w.u16(narrow(self.conversations.len())?);
        for conversation in &self.conversations {
            conversation.write(w)?;
        }
        w.u16(narrow(self.parts.len())?);
        for part in &self.parts {
            part.write(w);
        }
        write_extensions(&[], w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != BACKUP_VERSION {
            return Err(Error::UnknownVersion);
        }
        let account = AccountId::from_bytes(r.array()?);
        let written_at = UnixTime::from_secs(r.u64()?);
        let mut conversations: Vec<BackupConversation> = Vec::new();
        for _ in 0..r.u16()? {
            let conversation = BackupConversation::read(&mut r)?;
            if conversations
                .last()
                .is_some_and(|previous| previous.group_id >= conversation.group_id)
            {
                return Err(Error::Malformed);
            }
            conversations.push(conversation);
        }
        let mut parts = Vec::new();
        for _ in 0..r.u16()? {
            parts.push(BackupPart::read(&mut r)?);
        }
        read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            account,
            written_at,
            conversations,
            parts,
        })
    }
}

impl Structure for BackupIndex {
    const STRUCTURE_TYPE: StructureType = StructureType::BackupIndex;
}

impl Signed<BackupIndex> {
    /// Verifies the index against `device_key`, a device key that a root key
    /// of `account` certified. One that was revoked since counts as well:
    /// the history of a phone that is gone is what a person restores.
    ///
    /// # Errors
    ///
    /// The envelope errors, the payload errors, then
    /// [`Error::WrongAccount`] and [`Error::NotYetValid`].
    pub fn verify(
        &self,
        device_key: &VerifyingKey,
        account: &AccountId,
        now: UnixTime,
    ) -> Result<VerifiedBackupIndex, Error> {
        let index = envelope::open(self, device_key)?;
        if index.account != *account {
            return Err(Error::WrongAccount);
        }
        check_not_future(index.written_at, now)?;
        Ok(Verified::new(self.clone(), index))
    }

    /// Seals the index to the backup key of the account, which the caller has
    /// verified ([`BackupKey`](crate::identity::BackupKey)). Whoever opens it
    /// can seal it again to another key, and its signature stays that of the
    /// device that wrote it.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `backup_key` is not ML-KEM-1024,
    /// and [`Error::Signing`] if the random source fails.
    pub fn seal_to(&self, backup_key: &EncapsulationKey) -> Result<SealedBackupIndex, Error> {
        if backup_key.algorithm() != BACKUP_KEY_ALGORITHM {
            return Err(Error::UnsupportedAlgorithm);
        }
        let (ciphertext, secret) = backup_key.encapsulate().map_err(|_| Error::Signing)?;
        let mut w = Writer::new();
        w.bytes(&BACKUP_INDEX_MAGIC);
        w.u8(BACKUP_VERSION);
        w.bytes(ContentHash::of(backup_key.as_bytes()).as_bytes());
        w.bytes(ciphertext.as_bytes());
        let mut bytes = w.into_vec();
        let sealed = sealing_key(&secret, &bytes)
            .seal(self.as_bytes(), b"")
            .map_err(|_| Error::Signing)?;
        bytes.extend_from_slice(&sealed);
        SealedBackupIndex::from_bytes(&bytes)
    }
}

/// The key that seals an index: from the KEM shared secret and the hash of
/// everything before the sealed bytes.
fn sealing_key(shared_secret: &SharedSecret, open_part: &[u8]) -> SymmetricKey {
    derive_key(
        BACKUP_INDEX_CONTEXT,
        &[
            shared_secret.as_bytes(),
            ContentHash::of(open_part).as_bytes(),
        ],
    )
}

/// An index as the hub keeps it. Without the recovery phrase it shows only
/// which backup key it is sealed to, and its size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedBackupIndex {
    bytes: Box<[u8]>,
    recipient: ContentHash,
    ciphertext: KemCiphertext,
}

impl SealedBackupIndex {
    /// Reads the open part. Nothing in it is proven until
    /// [`open`](Self::open) succeeds.
    ///
    /// # Errors
    ///
    /// [`Error::OverLimit`] above [`MAX_SEALED_BACKUP_INDEX_LEN`],
    /// [`Error::Malformed`], [`Error::UnknownVersion`], and
    /// [`Error::UnsupportedAlgorithm`] for a KEM ciphertext that is not
    /// ML-KEM-1024.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > MAX_SEALED_BACKUP_INDEX_LEN {
            return Err(Error::OverLimit);
        }
        let mut r = Reader::new(bytes);
        if r.array::<4>()? != BACKUP_INDEX_MAGIC {
            return Err(Error::Malformed);
        }
        if r.u8()? != BACKUP_VERSION {
            return Err(Error::UnknownVersion);
        }
        let recipient = ContentHash::from_bytes(&r.array::<32>()?).map_err(|_| Error::Malformed)?;
        let ciphertext = r.bytes(CIPHERTEXT_LEN)?;
        if ciphertext.first() != Some(&ML_KEM_1024_CIPHERTEXT_TAG) {
            return Err(Error::UnsupportedAlgorithm);
        }
        let ciphertext = KemCiphertext::from_bytes(ciphertext).map_err(|_| Error::Malformed)?;
        Ok(Self {
            bytes: bytes.into(),
            recipient,
            ciphertext,
        })
    }

    /// The bytes, as the hub keeps them.
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The BLAKE3 hash of the encoded backup key that the index says it is
    /// sealed to. If it is not the one of the phrase at hand, an earlier
    /// phrase may open the index.
    pub fn recipient(&self) -> ContentHash {
        self.recipient
    }

    /// Opens the index with the pair of the recovery phrase
    /// ([`backup_key_pair`](crate::identity::backup_key_pair)). Anyone who
    /// knows the backup key can seal, so only
    /// [`verify`](SignedBackupIndex::verify) says who wrote it.
    ///
    /// # Errors
    ///
    /// [`Error::BadSignature`] if it is sealed to another key or was changed,
    /// then the errors of [`Signed::from_bytes`].
    pub fn open(&self, pair: &DecapsulationKey) -> Result<SignedBackupIndex, Error> {
        let (open_part, sealed) = self
            .bytes
            .split_at_checked(OPEN_LEN)
            .ok_or(Error::Malformed)?;
        let secret = pair
            .decapsulate(&self.ciphertext)
            .map_err(|_| Error::UnsupportedAlgorithm)?;
        let envelope = sealing_key(&secret, open_part)
            .open(sealed, b"")
            .map_err(|_| Error::BadSignature)?;
        Signed::from_bytes(&envelope)
    }
}
