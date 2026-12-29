//! Openers: the passkeys and key files that open an account (identity
//! section 21).

use core::fmt;

use ws_crypto::SigningKey;
use ws_protocol::directory::{SignInAnswer, SignedRootKeyStatement, open_account};
use ws_protocol::identity::{
    self, Audience, OPENER_SECRET_LEN, OpenerKind, OpenerRequest, OpenerShare, Openers,
    ROOT_KEY_ALGORITHM, SignedOpenerRequest, SignedOpeners,
};
use ws_protocol::post::KeyStatus;
use ws_protocol::{AccountId, KeyId, UnixTime};
use zeroize::Zeroizing;

use crate::encoding::{self, hex};
use crate::error::{ErrorCode, Result};
use crate::{RootKey, Session, ViewerState};

/// What the holder of a passkey or a key file has in hand (identity section
/// 21.1).
///
/// It opens the account, and has no stored form. Make one for the act that
/// needs it, and drop it.
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Opener {
    opener: identity::Opener,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Opener {
    /// The opener with these 32 secret bytes: what the passkey computed, or
    /// what the key file holds. Wipes `secret`.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for another length.
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn from_secret(secret: Vec<u8>) -> Result<Self> {
        let secret = Zeroizing::new(secret);
        let secret: Zeroizing<[u8; OPENER_SECRET_LEN]> = Zeroizing::new(encoding::array(&secret)?);
        Ok(Self {
            opener: identity::Opener::from_secret(&secret),
        })
    }

    /// The hash of the public key, 32 bytes. It names the opener in the list,
    /// and a device that signs in asks the hub with it. It says nothing of
    /// the secret.
    pub fn id(&self) -> Vec<u8> {
        self.opener.public_key_hash().as_bytes().to_vec()
    }

    /// The entry of this opener for the list of `account` on the hub whose
    /// root key is `hub_root_key`. `root_key` is the encoded root key that is
    /// to sign the list: the one this device pinned, or the new one that is
    /// about to take its place.
    ///
    /// `credential_id` is that of the passkey, or `None` for a key file.
    /// `name` is what the person reads in the list, 1 to 64 bytes. Of
    /// `made_at`, the device's clock, the entry keeps the day.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) or
    /// [`UnsupportedAlgorithm`](ErrorCode::UnsupportedAlgorithm) for an
    /// account or a key that does not decode or is of another kind,
    /// [`OverLimit`](ErrorCode::OverLimit) for a name or a credential id that
    /// is too long, and [`Malformed`](ErrorCode::Malformed) for an empty one
    /// or a name that the list refuses.
    pub fn entry(
        &self,
        account: &[u8],
        hub_root_key: &[u8],
        root_key: &[u8],
        credential_id: Option<Vec<u8>>,
        name: &str,
        made_at: u64,
    ) -> Result<OpenerEntry> {
        let account = encoding::account(account)?;
        let audience = encoding::hub_audience(hub_root_key)?;
        let root_key = encoding::verifying_key(root_key, ROOT_KEY_ALGORITHM)?;
        let kind = credential_id.map_or(OpenerKind::KeyFile, |id| OpenerKind::Passkey {
            credential_id: id.into(),
        });
        let made_at = UnixTime::from_secs(made_at);
        let entry = self
            .opener
            .entry(&audience, account, &root_key, kind, name, made_at)?;
        Ok(OpenerEntry {
            account,
            audience,
            entry,
        })
    }

    /// Opens the copy of the root secret that is sealed to this opener, on a
    /// device that knows the account. `root_key` is the encoded root key it
    /// pinned. A device that signs in calls [`ViewerState::sign_in`].
    ///
    /// # Errors
    ///
    /// The parse errors of a share,
    /// [`WrongAccount`](ErrorCode::WrongAccount) for one of another account,
    /// [`WrongSigner`](ErrorCode::WrongSigner) for one of another root key,
    /// and [`BadSignature`](ErrorCode::BadSignature) for one that is sealed to
    /// another opener or was changed.
    pub fn open_share(&self, account: &[u8], root_key: &[u8], share: &[u8]) -> Result<RootKey> {
        let account = encoding::account(account)?;
        let root_key = encoding::verifying_key(root_key, ROOT_KEY_ALGORITHM)?;
        let share = OpenerShare::from_bytes(share)?;
        let key = self.opener.open_share(&share, &account, &root_key)?;
        Ok(RootKey::new(key))
    }
}

impl fmt::Debug for Opener {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Opener")
            .field("id", &hex(&self.id()))
            .finish_non_exhaustive()
    }
}

/// An opener as the person reads it in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct OpenerInfo {
    /// What [`Opener::id`] gives for this opener.
    pub id: Vec<u8>,
    /// The credential id of a passkey, or `None` for a key file.
    pub credential_id: Option<Vec<u8>>,
    /// The name that whoever made the entry chose.
    pub name: String,
    /// The day on which it was made, by the clock of that device, in days
    /// since 1 January 1970 in UTC.
    pub made_on: u32,
}

impl OpenerInfo {
    fn of(entry: &identity::OpenerEntry) -> Self {
        Self {
            id: entry.public_key_hash().as_bytes().to_vec(),
            credential_id: match entry.kind() {
                OpenerKind::Passkey { credential_id } => Some(credential_id.to_vec()),
                OpenerKind::KeyFile => None,
            },
            name: entry.name().into(),
            made_on: entry.made_on(),
        }
    }
}

/// An opener that is to come into the list of its account: made on this
/// device by [`Opener::entry`], or asked for by another device of the
/// account ([`ViewerState::verify_opener_request`]).
#[derive(Debug)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct OpenerEntry {
    account: AccountId,
    /// The hub in its tag. The entry itself does not say it, and with another
    /// hub's the opener would open nothing at a sign-in.
    audience: Audience,
    entry: identity::OpenerEntry,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl OpenerEntry {
    /// What the person reads of it.
    pub fn info(&self) -> OpenerInfo {
        OpenerInfo::of(&self.entry)
    }
}

/// The verified list of an account's openers, or that it has none yet.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct OpenerList {
    account: AccountId,
    audience: Audience,
    /// The envelope, the key id of the root key that signed it, and what it
    /// says.
    signed: Option<(Vec<u8>, KeyId, Openers)>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl OpenerList {
    /// The list of an account that has no list yet, on the hub whose root key
    /// is `hub_root_key`.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) and
    /// [`UnsupportedAlgorithm`](ErrorCode::UnsupportedAlgorithm).
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn none(account: &[u8], hub_root_key: &[u8]) -> Result<Self> {
        Ok(Self {
            account: encoding::account(account)?,
            audience: encoding::hub_audience(hub_root_key)?,
            signed: None,
        })
    }

    /// The openers. Before anybody signs a list that follows this one, the
    /// person has to see each of them (identity section 21.6).
    pub fn openers(&self) -> Vec<OpenerInfo> {
        self.entries().iter().map(OpenerInfo::of).collect()
    }

    /// The envelope, to keep as the newest list that this device has seen.
    pub fn envelope(&self) -> Option<Vec<u8>> {
        self.signed.as_ref().map(|(envelope, ..)| envelope.clone())
    }
}

// Not for bindings: UniFFI exports every method of a block it is on.
impl OpenerList {
    fn of(envelope: &[u8], root_key: KeyId, list: &Openers) -> Self {
        Self {
            account: list.account(),
            audience: *list.audience(),
            signed: Some((envelope.to_vec(), root_key, list.clone())),
        }
    }

    fn entries(&self) -> &[identity::OpenerEntry] {
        self.signed
            .as_ref()
            .map_or(&[], |(.., list)| list.entries())
    }
}

/// The copy of the root secret for one opener.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SealedToOpener {
    /// What [`Opener::id`] gives for the opener.
    pub id: Vec<u8>,
    /// The copy, which only this opener opens.
    pub share: Vec<u8>,
}

/// A new list, with the copies that the hub does not have yet.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SignedOpenerList {
    /// The envelope of the list.
    pub envelope: Vec<u8>,
    /// A copy for each opener that needs one: the new one, and with another
    /// root key than before every one.
    pub shares: Vec<SealedToOpener>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl RootKey {
    /// Signs the list that follows `before`, with the openers of it that
    /// `keep` names by id, and seals this root key to them if `before` is of
    /// another root key. So the same call removes an opener and takes those
    /// that stay along to a new root key.
    ///
    /// Call it only because the person changed something, after they saw every
    /// opener of `before` (identity section 21.6). `signed_at` is the device's
    /// clock.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for an id that `before` does
    /// not have, [`Malformed`](ErrorCode::Malformed) for one that is there
    /// twice, [`OverLimit`](ErrorCode::OverLimit), and the signing errors.
    pub fn sign_openers(
        &self,
        before: &OpenerList,
        keep: Vec<Vec<u8>>,
        signed_at: u64,
    ) -> Result<SignedOpenerList> {
        self.list_after(before, &keep, None, signed_at)
    }

    /// As [`sign_openers`](Self::sign_openers), and adds `opener`, which was
    /// made for this root key.
    ///
    /// # Errors
    ///
    /// Those of [`sign_openers`](Self::sign_openers),
    /// [`WrongAccount`](ErrorCode::WrongAccount) for an opener of another
    /// account, [`WrongAudience`](ErrorCode::WrongAudience) for one that was
    /// made for another hub, [`OpenerMismatch`](ErrorCode::OpenerMismatch)
    /// for one that was made for another root key, and
    /// [`Malformed`](ErrorCode::Malformed) for one that `keep` names already.
    pub fn sign_openers_with(
        &self,
        before: &OpenerList,
        keep: Vec<Vec<u8>>,
        opener: &OpenerEntry,
        signed_at: u64,
    ) -> Result<SignedOpenerList> {
        self.list_after(before, &keep, Some(opener), signed_at)
    }
}

// Not for bindings: UniFFI exports every method of a block it is on.
impl RootKey {
    fn list_after(
        &self,
        before: &OpenerList,
        keep: &[Vec<u8>],
        added: Option<&OpenerEntry>,
        signed_at: u64,
    ) -> Result<SignedOpenerList> {
        let own = KeyId::of(self.signing_key().verifying_key());
        let last = before.signed.as_ref().filter(|(_, by, _)| *by == own);
        let number = match last {
            Some((.., list)) => list.number().checked_add(1).ok_or(ErrorCode::OverLimit)?,
            None => 1,
        };
        let mut entries = keep
            .iter()
            .map(|id| {
                let has = |entry: &&identity::OpenerEntry| {
                    entry.public_key_hash().as_bytes().as_slice() == id.as_slice()
                };
                let entry = before.entries().iter().find(has).cloned();
                Ok(entry.ok_or(ErrorCode::InvalidInput)?)
            })
            .collect::<Result<Vec<_>>>()?;
        // The hub has the copies of the same root key already.
        let mut sealed = if last.is_some() {
            Vec::new()
        } else {
            entries.clone()
        };
        if let Some(added) = added {
            if added.account != before.account {
                return Err(ErrorCode::WrongAccount.into());
            }
            if added.audience != before.audience {
                return Err(ErrorCode::WrongAudience.into());
            }
            if added.entry.tagged_root_key() != own {
                return Err(ErrorCode::OpenerMismatch.into());
            }
            entries.push(added.entry.clone());
            sealed.push(added.entry.clone());
        }
        let signed_at = UnixTime::from_secs(signed_at);
        let list = Openers::new(before.audience, before.account, entries, number, signed_at)?;
        let shares = sealed
            .iter()
            .map(|entry| {
                let share =
                    OpenerShare::seal(before.account, self.signing_key(), entry.public_key())?;
                Ok(SealedToOpener {
                    id: entry.public_key_hash().as_bytes().to_vec(),
                    share: share.as_bytes().to_vec(),
                })
            })
            .collect::<Result<_>>()?;
        Ok(SignedOpenerList {
            envelope: list.sign(self.signing_key())?.as_bytes().to_vec(),
            shares,
        })
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Session {
    /// Asks the other devices of the account to add `opener`, which this
    /// device made and cannot add itself, because it has no opener at hand
    /// (identity section 21.6). Returns the envelope.
    ///
    /// # Errors
    ///
    /// [`WrongAccount`](ErrorCode::WrongAccount) for an opener of another
    /// account, [`WrongAudience`](ErrorCode::WrongAudience) for one that was
    /// made for another hub, [`SignedOut`](ErrorCode::SignedOut) after a
    /// sign-out, and [`SigningFailed`](ErrorCode::SigningFailed).
    pub fn request_opener(&self, opener: &OpenerEntry, signed_at: u64) -> Result<Vec<u8>> {
        let account = encoding::account(&self.account())?;
        if opener.account != account {
            return Err(ErrorCode::WrongAccount.into());
        }
        if opener.audience != self.hub() {
            return Err(ErrorCode::WrongAudience.into());
        }
        let signed_at = UnixTime::from_secs(signed_at);
        let request = OpenerRequest::new(self.hub(), account, opener.entry.clone(), signed_at);
        self.with_key(|key| Ok(request.sign(key)?.as_bytes().to_vec()))
    }
}

/// An account that a passkey or a key file opened on a device that knew
/// nothing of it.
#[derive(Debug)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct OpenedAccount {
    account: AccountId,
    root_key: SigningKey,
    openers: OpenerList,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl OpenedAccount {
    /// The account id, 16 bytes.
    pub fn account(&self) -> Vec<u8> {
        self.account.as_bytes().to_vec()
    }

    /// The root key, to certify this device's key. Neither store it nor show
    /// its phrase.
    pub fn root_key(&self) -> RootKey {
        let seed = self.root_key.export_seed();
        RootKey::new(SigningKey::from_random_seed(ROOT_KEY_ALGORITHM, seed))
    }

    /// The openers of the account.
    pub fn openers(&self) -> OpenerList {
        self.openers.clone()
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ViewerState {
    /// Signs in with `opener` on a device that knows nothing of the account
    /// (identity section 21.5). The rest is what the hub answered to the
    /// opener's id: the sealed copy, the list of openers, the root key
    /// statement and the root key changes, oldest first. Pins the root key.
    ///
    /// On an error the device stops: it sends nothing more, and does not
    /// offer to go on. Nothing is pinned then.
    ///
    /// # Errors
    ///
    /// The code of the first step of section 21.5 that fails, and
    /// [`Expired`](ErrorCode::Expired) or
    /// [`RootKeyChanged`](ErrorCode::RootKeyChanged) if this state knows the
    /// account with a later or another root key.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "bindings pass lists of byte strings by value"
    )]
    pub fn sign_in(
        &self,
        opener: &Opener,
        share: &[u8],
        openers: &[u8],
        statement: &[u8],
        changes: Vec<Vec<u8>>,
        system_time: u64,
    ) -> Result<OpenedAccount> {
        let changes: Vec<&[u8]> = changes.iter().map(Vec::as_slice).collect();
        let answer = SignInAnswer {
            share,
            openers,
            statement,
            changes: &changes,
        };
        self.with_state(system_time, |state, now| {
            let opened = open_account(&opener.opener, &answer, state.keyring(), now)?;
            let statement = SignedRootKeyStatement::from_bytes(statement)?;
            // A way back in the chain lies before the root key in the opener's
            // tag, or `open_account` would have refused it: the holder of the
            // opener is the person who took it, and needs no telling.
            let root_key = opened.root_key.verifying_key();
            state.pin_recovered(&opened.account, &statement, &changes, now, root_key)?;
            let signer = KeyId::of(root_key);
            Ok(OpenedAccount {
                account: opened.account,
                root_key: opened.root_key,
                openers: OpenerList::of(openers, signer, opened.openers.contents()),
            })
        })
    }

    /// Verifies the list of the openers of `account` against the root key
    /// pinned for it. `newest` is the envelope of the newest list that this
    /// device has seen: an older one of the same root key never takes its
    /// place. One of an earlier root key does not count.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for an account that is not
    /// 16 bytes or has no pin, the errors of identity section 21.4, and
    /// [`BrokenChain`](ErrorCode::BrokenChain) for a list that is older than
    /// `newest`.
    pub fn verify_openers(
        &self,
        account: &[u8],
        envelope: &[u8],
        newest: Option<Vec<u8>>,
        system_time: u64,
    ) -> Result<OpenerList> {
        let account = encoding::account(account)?;
        let (root_key, now) = self.pinned(&account, system_time);
        let root_key = root_key.ok_or(ErrorCode::InvalidInput)?;
        let audience = self.audience();
        let signer = KeyId::of(&root_key);
        let newest = newest
            .map(|bytes| SignedOpeners::from_bytes(&bytes))
            .transpose()?
            .filter(|list| list.signer_key_id() == signer)
            .map(|list| list.verify(&root_key, &account, &audience, None, now))
            .transpose()?;
        let held = newest.as_ref().map(|list| list.contents());
        let list = SignedOpeners::from_bytes(envelope)?
            .verify(&root_key, &account, &audience, held, now)?;
        Ok(OpenerList::of(envelope, signer, list.contents()))
    }

    /// Verifies that a device of `account` asks for an opener: the device of
    /// `standing`, a fresh key standing answer of the directory. Show the
    /// person what it asks for, and sign a list with it only after their
    /// consent.
    ///
    /// # Errors
    ///
    /// The errors of a standing answer,
    /// [`WrongAccount`](ErrorCode::WrongAccount) for one about another
    /// account, [`WrongSigner`](ErrorCode::WrongSigner) for a device that is
    /// revoked or did not sign the request,
    /// [`InvalidInput`](ErrorCode::InvalidInput) for an account that is not
    /// 16 bytes or has no pin, and the errors of identity section 21.6.
    pub fn verify_opener_request(
        &self,
        account: &[u8],
        standing: &[u8],
        request: &[u8],
        system_time: u64,
    ) -> Result<OpenerEntry> {
        let account = encoding::account(account)?;
        let (root_key, _) = self.pinned(&account, system_time);
        let root_key = root_key.ok_or(ErrorCode::InvalidInput)?;
        let (device_key, now) = self.active_device_key(&account, standing, system_time)?;
        let audience = self.audience();
        let request = SignedOpenerRequest::from_bytes(request)?.verify(
            &device_key,
            &account,
            &audience,
            KeyStatus::Active,
            &root_key,
            now,
        )?;
        Ok(OpenerEntry {
            account,
            audience,
            entry: request.contents().entry().clone(),
        })
    }
}
