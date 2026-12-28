//! Approval of a new device by one that is signed in, section 22 of
//! `docs/protocol/identity.md`.
//!
//! One of the two devices shows an [`ApprovalCode`], the other scans it. What
//! they then say to each other goes through a box at the hub, which cannot
//! read it:
//!
//! - The new device is a [`NewDevice`]. It puts its **offer** into the box: its
//!   device key, and a key to which the answer is sealed.
//! - The device that is signed in gets an [`OfferedDevice`] from an offer that
//!   is proven to be that of the device in front of the person, and answers it
//!   with a certificate of the account's root key. If the new device showed the
//!   code, the code proves the offer ([`OfferedDevice::from_code`]). If not, six
//!   digits do, which the person types: a [`ShownApproval`] takes one offer,
//!   and becomes an [`UnconfirmedOffer`].
//!
//! No message is signed. Each is sealed under a key of its own from the 32
//! random bytes in the code.

use ws_crypto::{
    ContentHash, DecapsulationKey, EncapsulationKey, KemAlgorithm, KemCiphertext, SigningKey,
    SymmetricKey, VerifyingKey, derive_key,
};
use zeroize::Zeroizing;

use crate::{
    AccountId, Error, UnixTime,
    codec::{Reader, Writer},
    identity::{
        Audience, DEVICE_KEY_ALGORITHM, DeviceCertificate, SignedDeviceCertificate,
        VerifiedDeviceCertificate,
        root_key_change::{read_root_key, read_tagged},
    },
    limits::APPROVAL_LIFETIME_SECS,
};

/// The version of the code and of the sealed messages.
pub const APPROVAL_VERSION: u8 = 1;

/// The context of the key derivation that names the box at the hub.
pub const APPROVAL_BOX_CONTEXT: &str = "whitespace/identity/v1/approval-box";

/// The context of the key derivation for the key of each message.
pub const APPROVAL_KEY_CONTEXT: &str = "whitespace/identity/v1/approval-key";

/// The context of the key derivation for the six digits.
pub const APPROVAL_DIGITS_CONTEXT: &str = "whitespace/identity/v1/approval-digits";

/// Length of the random part of a code, and of the nonce behind the digits.
pub const APPROVAL_SECRET_LEN: usize = 32;

/// The only parameter set of the key that the answer is sealed to.
pub const APPROVAL_KEM_ALGORITHM: KemAlgorithm = KemAlgorithm::MlKem1024;

const DEVICE_KEY_LEN: usize = DEVICE_KEY_ALGORITHM.verifying_key_len();
const RECEIVING_KEY_LEN: usize = APPROVAL_KEM_ALGORITHM.encapsulation_key_len();
const CIPHERTEXT_LEN: usize = APPROVAL_KEM_ALGORITHM.ciphertext_len();

/// The `ws-crypto` tag bytes of the two keys in an offer and of the ciphertext
/// in an answer.
const ML_DSA_65_VERIFYING_KEY_TAG: u8 = 0x31;
const ML_KEM_1024_ENCAPSULATION_KEY_TAG: u8 = 0x21;
const ML_KEM_1024_CIPHERTEXT_TAG: u8 = 0x22;

/// How a code begins, before the letter that says who shows it.
const CODE_PREFIX: &str = "WS";
const CODE_VERSION: &str = "1";

/// Which device shows the code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShownBy {
    /// The device that wants in. Byte 1, letter `N`.
    NewDevice,
    /// The device that is signed in. Byte 2, letter `S`.
    SignedInDevice,
}

impl ShownBy {
    const fn code(self) -> u8 {
        match self {
            Self::NewDevice => 1,
            Self::SignedInDevice => 2,
        }
    }

    const fn letter(self) -> &'static str {
        match self {
            Self::NewDevice => "N",
            Self::SignedInDevice => "S",
        }
    }
}

/// The two messages that are sealed.
#[derive(Clone, Copy)]
enum Message {
    Offer = 1,
    Answer = 2,
}

/// What a QR code of section 22.1 holds: 32 random bytes that both devices
/// know from then on, and a hash that binds the device that shows it.
///
/// Whoever photographs the code has all of it. `Debug` shows no secret.
#[derive(Clone)]
pub struct ApprovalCode {
    shown_by: ShownBy,
    secret: Zeroizing<[u8; APPROVAL_SECRET_LEN]>,
    /// Of the sealed offer if the new device shows the code, and otherwise of
    /// the nonce.
    bound: ContentHash,
}

impl core::fmt::Debug for ApprovalCode {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ApprovalCode")
            .field("shown_by", &self.shown_by)
            .finish_non_exhaustive()
    }
}

impl ApprovalCode {
    /// Which device shows it.
    pub fn shown_by(&self) -> ShownBy {
        self.shown_by
    }

    /// The name of the box at the hub. It tells nothing of the rest.
    pub fn box_name(&self) -> [u8; 32] {
        *derive_key(APPROVAL_BOX_CONTEXT, &[&self.secret[..]]).export_bytes()
    }

    /// The text of the QR code, in the characters of its alphanumeric mode. It
    /// is no web address, so that a phone's camera does nothing with it.
    pub fn to_text(&self) -> Zeroizing<String> {
        let mut text = Zeroizing::new(String::new());
        text.push_str(CODE_PREFIX);
        text.push_str(CODE_VERSION);
        text.push_str(self.shown_by.letter());
        for byte in self.secret.iter().chain(self.bound.as_bytes()) {
            for half in [byte >> 4, byte & 15] {
                let digit = char::from_digit(u32::from(half), 16).unwrap_or_default();
                text.push(digit.to_ascii_uppercase());
            }
        }
        text
    }

    /// Reads the text of a QR code.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for a text that is no approval code, and
    /// [`Error::UnknownVersion`] for a code of another version.
    pub fn from_text(text: &str) -> Result<Self, Error> {
        let rest = text.strip_prefix(CODE_PREFIX).ok_or(Error::Malformed)?;
        let Some(rest) = rest.strip_prefix(CODE_VERSION) else {
            let digit = rest.starts_with(|c: char| c.is_ascii_digit());
            return Err(if digit {
                Error::UnknownVersion
            } else {
                Error::Malformed
            });
        };
        let (shown_by, digits) = [ShownBy::NewDevice, ShownBy::SignedInDevice]
            .into_iter()
            .find_map(|by| Some((by, rest.strip_prefix(by.letter())?)))
            .ok_or(Error::Malformed)?;
        let mut bytes = Zeroizing::new([0u8; 2 * APPROVAL_SECRET_LEN]);
        let mut halves = digits.chars().map(|c| match c {
            '0'..='9' | 'A'..='F' => c
                .to_digit(16)
                .and_then(|half| u8::try_from(half).ok())
                .ok_or(Error::Malformed),
            _ => Err(Error::Malformed),
        });
        for byte in bytes.iter_mut() {
            let mut half = || halves.next().ok_or(Error::Malformed)?;
            *byte = half()? << 4 | half()?;
        }
        if halves.next().is_some() {
            return Err(Error::Malformed);
        }
        let mut r = Reader::new(&bytes[..]);
        Ok(Self {
            shown_by,
            secret: Zeroizing::new(r.array()?),
            bound: ContentHash::from_bytes(&r.array::<32>()?).map_err(|_| Error::Malformed)?,
        })
    }

    /// The key of `message`, from the random bytes, the hub, who shows the
    /// code, and `parts`, each of a fixed length for one message.
    fn key(&self, audience: &Audience, message: Message, parts: &[&[u8]]) -> SymmetricKey {
        let labels = [self.shown_by.code(), message as u8];
        let mut all: Vec<&[u8]> = vec![&self.secret[..], audience.as_bytes(), &labels];
        all.extend(parts);
        derive_key(APPROVAL_KEY_CONTEXT, &all)
    }

    /// The device keys in the sealed offer `offer`.
    fn read_offer(
        &self,
        audience: &Audience,
        offer: &[u8],
    ) -> Result<(VerifyingKey, EncapsulationKey), Error> {
        let (open, sealed) = split_version(offer)?;
        let plain = self
            .key(audience, Message::Offer, &[])
            .open(sealed, open)
            .map_err(|_| Error::BadSignature)?;
        let mut r = Reader::new(&plain);
        let device = read_tagged(&mut r, DEVICE_KEY_LEN, ML_DSA_65_VERIFYING_KEY_TAG)?;
        let receiving = read_tagged(&mut r, RECEIVING_KEY_LEN, ML_KEM_1024_ENCAPSULATION_KEY_TAG)?;
        r.finish()?;
        Ok((
            VerifyingKey::from_bytes(device).map_err(|_| Error::Malformed)?,
            EncapsulationKey::from_bytes(receiving).map_err(|_| Error::Malformed)?,
        ))
    }

    /// The six digits for the sealed offer `offer` and the nonce of the device
    /// that shows the code.
    fn digits(
        &self,
        audience: &Audience,
        offer: &[u8],
        nonce: &[u8; APPROVAL_SECRET_LEN],
    ) -> String {
        let offer = ContentHash::of(offer);
        let parts: [&[u8]; 4] = [
            &self.secret[..],
            audience.as_bytes(),
            offer.as_bytes(),
            nonce,
        ];
        let derived = derive_key(APPROVAL_DIGITS_CONTEXT, &parts);
        let first = derived.export_bytes().first_chunk().copied();
        let number = u64::from_be_bytes(first.unwrap_or_default()) % 1_000_000;
        format!("{number:06}")
    }
}

/// The version byte of a message, which its seal covers, and the rest.
fn split_version(message: &[u8]) -> Result<(&[u8], &[u8]), Error> {
    let (open, rest) = message.split_at_checked(1).ok_or(Error::Malformed)?;
    if open != [APPROVAL_VERSION] {
        return Err(Error::UnknownVersion);
    }
    Ok((open, rest))
}

/// The side of the device that wants in.
///
/// Its keys are in no store until the account's root key certified them, so a
/// device that gives up drops this and leaves nothing behind.
pub struct NewDevice {
    audience: Audience,
    code: ApprovalCode,
    device_key: SigningKey,
    receiving_key: DecapsulationKey,
    offer: Vec<u8>,
    /// Whether the code binds the offer, or [`digits`](Self::digits) saw the
    /// nonce that it binds.
    may_open: bool,
}

impl core::fmt::Debug for NewDevice {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("NewDevice")
            .field("code", &self.code)
            .finish_non_exhaustive()
    }
}

/// What a device that is signed in answered: the account that takes the new
/// device in.
#[derive(Debug, Clone)]
pub struct Approved {
    /// The account. Whoever photographed the code can name one of theirs, so
    /// the person has to see whose it is.
    pub account: AccountId,
    /// The root key that signed the certificate. The device compares it with
    /// the root key statement of the account (directory section 11.4).
    pub root_key: VerifyingKey,
    /// The certificate of the new device's key.
    pub certificate: VerifiedDeviceCertificate,
}

impl NewDevice {
    /// A new device that shows the code itself. `secret` is fresh from a secure
    /// random source, as both keys are.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `device_key` is not ML-DSA-65 or
    /// `receiving_key` not ML-KEM-1024, and [`Error::Signing`] if the random
    /// source fails.
    pub fn show(
        audience: Audience,
        secret: [u8; APPROVAL_SECRET_LEN],
        device_key: SigningKey,
        receiving_key: DecapsulationKey,
    ) -> Result<Self, Error> {
        let code = ApprovalCode {
            shown_by: ShownBy::NewDevice,
            secret: Zeroizing::new(secret),
            // Of the offer, once it is there.
            bound: ContentHash::of(b""),
        };
        let mut device = Self::with(audience, code, device_key, receiving_key)?;
        device.code.bound = ContentHash::of(&device.offer);
        Ok(device)
    }

    /// A new device that scanned `code` from one that is signed in.
    ///
    /// # Errors
    ///
    /// [`Error::WrongStructureType`] if another new device shows `code`, and
    /// the errors of [`show`](Self::show).
    pub fn scan(
        audience: Audience,
        code: ApprovalCode,
        device_key: SigningKey,
        receiving_key: DecapsulationKey,
    ) -> Result<Self, Error> {
        if code.shown_by != ShownBy::SignedInDevice {
            return Err(Error::WrongStructureType);
        }
        Self::with(audience, code, device_key, receiving_key)
    }

    fn with(
        audience: Audience,
        code: ApprovalCode,
        device_key: SigningKey,
        receiving_key: DecapsulationKey,
    ) -> Result<Self, Error> {
        if device_key.algorithm() != DEVICE_KEY_ALGORITHM
            || receiving_key.algorithm() != APPROVAL_KEM_ALGORITHM
        {
            return Err(Error::UnsupportedAlgorithm);
        }
        let plain = [
            device_key.verifying_key().as_bytes(),
            receiving_key.encapsulation_key().as_bytes(),
        ]
        .concat();
        let sealed = code
            .key(&audience, Message::Offer, &[])
            .seal(&plain, &[APPROVAL_VERSION])
            .map_err(|_| Error::Signing)?;
        Ok(Self {
            may_open: code.shown_by == ShownBy::NewDevice,
            audience,
            code,
            device_key,
            receiving_key,
            offer: [&[APPROVAL_VERSION], &sealed[..]].concat(),
        })
    }

    /// The code: to show if this device made it, and to find the box.
    pub fn code(&self) -> &ApprovalCode {
        &self.code
    }

    /// The device key that asks to be certified.
    pub fn device_key(&self) -> &SigningKey {
        &self.device_key
    }

    /// The sealed offer, the first message in the box.
    pub fn offer(&self) -> &[u8] {
        &self.offer
    }

    /// The six digits that the person reads here and types on the other device,
    /// from the `nonce` that this one put into the box once it had the offer.
    /// From then on [`open_answer`](Self::open_answer) opens an answer.
    ///
    /// # Errors
    ///
    /// [`Error::WrongStructureType`] if this device shows the code, and
    /// [`Error::HashMismatch`] if `nonce` is not the one that the code binds:
    /// somebody else wrote into the box.
    pub fn digits(&mut self, nonce: &[u8]) -> Result<String, Error> {
        if self.code.shown_by != ShownBy::SignedInDevice {
            return Err(Error::WrongStructureType);
        }
        if ContentHash::of(nonce) != self.code.bound {
            return Err(Error::HashMismatch);
        }
        let nonce = nonce.try_into().map_err(|_| Error::Malformed)?;
        self.may_open = true;
        Ok(self.code.digits(&self.audience, &self.offer, nonce))
    }

    /// Opens the answer to this device's offer.
    ///
    /// # Errors
    ///
    /// [`Error::HashMismatch`] on a device that scanned the code, before
    /// [`digits`](Self::digits) saw the nonce that the code binds: no honest
    /// answer comes earlier; [`Error::UnknownVersion`] and
    /// [`Error::Malformed`]; [`Error::BadSignature`] for an answer to another
    /// offer, or one that was changed; [`Error::UnsupportedAlgorithm`] for a
    /// ciphertext that is not ML-KEM-1024 or a root key that is not ML-DSA-87; the errors of [`SignedDeviceCertificate::verify`]; and
    /// [`Error::WrongSigner`] for a certificate of another device key.
    pub fn open_answer(&self, answer: &[u8], now: UnixTime) -> Result<Approved, Error> {
        if !self.may_open {
            return Err(Error::HashMismatch);
        }
        let (_, rest) = split_version(answer)?;
        let mut r = Reader::new(rest);
        let ciphertext = read_tagged(&mut r, CIPHERTEXT_LEN, ML_KEM_1024_CIPHERTEXT_TAG)?;
        let sealed = r.remaining();
        let open = answer
            .get(..answer.len().saturating_sub(sealed.len()))
            .ok_or(Error::Malformed)?;
        let ciphertext = KemCiphertext::from_bytes(ciphertext).map_err(|_| Error::Malformed)?;
        let shared = self
            .receiving_key
            .decapsulate(&ciphertext)
            .map_err(|_| Error::UnsupportedAlgorithm)?;
        let offer = ContentHash::of(&self.offer);
        let parts: [&[u8]; 2] = [shared.as_bytes(), offer.as_bytes()];
        let plain = self
            .code
            .key(&self.audience, Message::Answer, &parts)
            .open(sealed, open)
            .map_err(|_| Error::BadSignature)?;
        let mut r = Reader::new(&plain);
        let account = AccountId::from_bytes(r.array()?);
        let root_key = read_root_key(&mut r)?;
        let certificate =
            SignedDeviceCertificate::from_bytes(r.remaining())?.verify(&root_key, &account, now)?;
        if certificate.contents().device_key() != self.device_key.verifying_key() {
            return Err(Error::WrongSigner);
        }
        Ok(Approved {
            account,
            root_key,
            certificate,
        })
    }
}

/// A device that asks to be let in, whose offer is proven to be the one of the
/// device in front of the person.
#[derive(Debug, Clone)]
pub struct OfferedDevice {
    audience: Audience,
    code: ApprovalCode,
    offer: ContentHash,
    device_key: VerifyingKey,
    receiving_key: EncapsulationKey,
}

impl OfferedDevice {
    /// The device that shows `code`, from the offer in its box.
    ///
    /// # Errors
    ///
    /// [`Error::WrongStructureType`] if a device that is signed in shows
    /// `code`; [`Error::HashMismatch`] if `offer` is not the one of the device
    /// that shows it; [`Error::BadSignature`] if it was made for another hub;
    /// and [`Error::UnknownVersion`], [`Error::Malformed`] and
    /// [`Error::UnsupportedAlgorithm`].
    pub fn from_code(audience: Audience, code: ApprovalCode, offer: &[u8]) -> Result<Self, Error> {
        if code.shown_by != ShownBy::NewDevice {
            return Err(Error::WrongStructureType);
        }
        if ContentHash::of(offer) != code.bound {
            return Err(Error::HashMismatch);
        }
        Self::read(audience, code, offer)
    }

    fn read(audience: Audience, code: ApprovalCode, offer: &[u8]) -> Result<Self, Error> {
        let (device_key, receiving_key) = code.read_offer(&audience, offer)?;
        Ok(Self {
            audience,
            code,
            offer: ContentHash::of(offer),
            device_key,
            receiving_key,
        })
    }

    /// Certifies the device for `account` with its root key `root_key`, and
    /// seals the answer to the device. Only after the person said yes.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `root_key` is not ML-DSA-87, and
    /// [`Error::Signing`].
    pub fn approve(
        &self,
        account: AccountId,
        root_key: &SigningKey,
        issued_at: UnixTime,
    ) -> Result<Vec<u8>, Error> {
        let certificate =
            DeviceCertificate::new(account, &self.device_key, issued_at)?.sign(root_key)?;
        let (ciphertext, shared) = self
            .receiving_key
            .encapsulate()
            .map_err(|_| Error::Signing)?;
        let mut w = Writer::new();
        w.u8(APPROVAL_VERSION);
        w.bytes(ciphertext.as_bytes());
        let mut answer = w.into_vec();
        let plain = [
            &account.as_bytes()[..],
            root_key.verifying_key().as_bytes(),
            certificate.as_bytes(),
        ]
        .concat();
        let parts: [&[u8]; 2] = [shared.as_bytes(), self.offer.as_bytes()];
        let sealed = self
            .code
            .key(&self.audience, Message::Answer, &parts)
            .seal(&plain, &answer)
            .map_err(|_| Error::Signing)?;
        answer.extend_from_slice(&sealed);
        Ok(answer)
    }
}

/// A device that is signed in and shows the code, before it has an offer.
///
/// It takes one offer and no second one: whoever photographed the code could
/// otherwise look for an offer with the digits of the first.
pub struct ShownApproval {
    audience: Audience,
    code: ApprovalCode,
    nonce: Zeroizing<[u8; APPROVAL_SECRET_LEN]>,
    shown_at: UnixTime,
}

impl core::fmt::Debug for ShownApproval {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ShownApproval")
            .field("code", &self.code)
            .finish_non_exhaustive()
    }
}

impl ShownApproval {
    /// Makes the code. `secret` and `nonce` are fresh from a secure random
    /// source, and `shown_at` is this device's clock.
    pub fn new(
        audience: Audience,
        secret: [u8; APPROVAL_SECRET_LEN],
        nonce: [u8; APPROVAL_SECRET_LEN],
        shown_at: UnixTime,
    ) -> Self {
        let code = ApprovalCode {
            shown_by: ShownBy::SignedInDevice,
            secret: Zeroizing::new(secret),
            bound: ContentHash::of(&nonce),
        };
        Self {
            audience,
            code,
            nonce: Zeroizing::new(nonce),
            shown_at,
        }
    }

    /// The code to show.
    pub fn code(&self) -> &ApprovalCode {
        &self.code
    }

    /// Takes the offer from the box, and no other afterwards. `now` is the
    /// clock that gave `shown_at`.
    ///
    /// # Errors
    ///
    /// [`Error::Expired`] once [`APPROVAL_LIFETIME_SECS`] passed since the code
    /// was made, or if the clock went back: the hub keeps the name of a box
    /// taken for that time only. And the errors of
    /// [`OfferedDevice::from_code`] but for the first two.
    pub fn take_offer(self, offer: &[u8], now: UnixTime) -> Result<UnconfirmedOffer, Error> {
        match now.as_secs().checked_sub(self.shown_at.as_secs()) {
            Some(age) if age < APPROVAL_LIFETIME_SECS => {}
            _ => return Err(Error::Expired),
        }
        let digits = self.code.digits(&self.audience, offer, &self.nonce);
        Ok(UnconfirmedOffer {
            device: OfferedDevice::read(self.audience, self.code, offer)?,
            nonce: self.nonce,
            digits,
        })
    }
}

/// The one offer that a [`ShownApproval`] took. Whose it is, nobody knows yet.
pub struct UnconfirmedOffer {
    device: OfferedDevice,
    nonce: Zeroizing<[u8; APPROVAL_SECRET_LEN]>,
    digits: String,
}

impl core::fmt::Debug for UnconfirmedOffer {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("UnconfirmedOffer").finish_non_exhaustive()
    }
}

impl UnconfirmedOffer {
    /// The nonce, which goes into the box now. The new device shows the digits
    /// once it has it.
    pub fn nonce(&self) -> &[u8; APPROVAL_SECRET_LEN] {
        &self.nonce
    }

    /// The offered device, for the six digits that the person read on it.
    ///
    /// # Errors
    ///
    /// [`Error::HashMismatch`] for other digits: the person mistyped, or the
    /// offer is of another device.
    pub fn confirm(&self, digits: &str) -> Result<&OfferedDevice, Error> {
        if digits == self.digits {
            Ok(&self.device)
        } else {
            Err(Error::HashMismatch)
        }
    }
}
