//! The check of a device that signs in with an opener and knows nothing of
//! the account yet: section 21.5 of `docs/protocol/identity.md`.

use ws_crypto::SigningKey;

use crate::{
    AccountId, Error, UnixTime,
    directory::{HubKeyring, RootKeyChain, RootKeyStep, SignedRootKeyStatement},
    identity::{Audience, Opener, OpenerShare, SignedOpeners, VerifiedOpeners},
};

/// What the hub hands to whoever asks with the hash of an opener's public
/// key. None of it is proven.
#[derive(Debug, Clone, Copy)]
pub struct SignInAnswer<'a> {
    /// The copy of the root secret, sealed to this opener.
    pub share: &'a [u8],
    /// The list of the account's openers.
    pub openers: &'a [u8],
    /// The account's root key statement.
    pub statement: &'a [u8],
    /// The root key changes of the account, oldest first.
    pub changes: &'a [&'a [u8]],
}

/// An account that its opener recognised.
#[derive(Debug)]
pub struct OpenedAccount {
    /// The account.
    pub account: AccountId,
    /// The account's root key. It wipes itself when dropped: the device
    /// certifies its device key with it, and forgets it.
    pub root_key: SigningKey,
    /// The list of the account's openers.
    pub openers: VerifiedOpeners,
}

/// Opens the account that belongs to `opener`, from what the hub answered.
///
/// The hub knows the public key to which copies are sealed, so it could seal
/// a root secret of its own and call it the account's. What it cannot make is
/// the tag of an entry. So the root key in the tag stands where a pin stands
/// for a device that knows the account (directory section 8.6): the changes
/// have to lead from it to the root key of the share, and its holder signed
/// each of them.
///
/// The device has sent nothing but the hash of the opener's public key so
/// far, and on an error it sends nothing more. Without one it pins the root
/// key by the same statement and changes
/// ([`RootKeyPins::pin_recovered`](super::RootKeyPins::pin_recovered) with the
/// root key of the share), which refuses an account that this device knows with
/// a later root key. [`RootKeyPins::pin`](super::RootKeyPins::pin) would also
/// refuse every account that took the way back by mail before it got the
/// opener.
///
/// It does not find a false change that the hub made together with somebody
/// who holds an older root secret of the account, section 21.7.
///
/// # Errors
///
/// In this order:
///
/// 1. The errors of [`OpenerShare::from_bytes`], [`Error::BadSignature`] if
///    the share is sealed to another opener or was changed, and
///    [`Error::WrongSigner`] if its secret is not that of the key it names.
/// 2. The errors of [`SignedOpeners::verify`] with the root key of the
///    share, and [`Error::OpenerMismatch`] if the list has no entry of this
///    opener.
/// 3. [`Error::OpenerMismatch`] if this opener did not make the tag of that
///    entry.
/// 4. The errors of [`SignedRootKeyStatement::verify`],
///    [`Error::WrongAccount`], [`Error::RootKeyChanged`] if the statement
///    names another root key than the share, the errors of
///    [`RootKeyChain::verify`], [`Error::RootKeyChanged`] if the changes do
///    not lead on from the root key in the tag, and
///    [`Error::RootKeyReplaced`] if the holder of the key before did not sign
///    one of those after it.
pub fn open_account(
    opener: &Opener,
    answer: &SignInAnswer<'_>,
    keyring: &HubKeyring,
    now: UnixTime,
) -> Result<OpenedAccount, Error> {
    let audience = Audience::of(keyring.root_key());

    let share = OpenerShare::from_bytes(answer.share)?;
    let account = share.account();
    let secret = opener.unseal(&share)?;
    let root_key = secret.verifying_key();

    let openers = SignedOpeners::from_bytes(answer.openers)?
        .verify(root_key, &account, &audience, None, now)?;
    let entry = openers
        .contents()
        .entry(&opener.public_key_hash())
        .ok_or(Error::OpenerMismatch)?;

    if !opener.made_tag_of(entry, &audience, &account) {
        return Err(Error::OpenerMismatch);
    }

    let statement = SignedRootKeyStatement::from_bytes(answer.statement)?.verify(keyring, now)?;
    if statement.contents().account() != account {
        return Err(Error::WrongAccount);
    }
    if statement.contents().root_key() != root_key {
        return Err(Error::RootKeyChanged);
    }
    let chain = RootKeyChain::verify(&account, root_key, answer.changes, &audience, now)?;
    let (_, since) = chain
        .since_key(&entry.tagged_root_key())
        .ok_or(Error::RootKeyChanged)?;
    // Named by what is allowed, so that no step of another kind passes.
    if !since
        .iter()
        .all(|step| matches!(step, RootKeyStep::Change(_)))
    {
        return Err(Error::RootKeyReplaced);
    }

    Ok(OpenedAccount {
        account,
        root_key: secret,
        openers,
    })
}
