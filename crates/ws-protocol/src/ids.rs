//! Identifiers and times.

use core::{fmt, fmt::Write as _, str::FromStr};

use ws_crypto::{ContentHash, VerifyingKey};

use crate::{Error, codec::Reader, codec::Writer};

/// The hash algorithm byte of a [`ContentId`]: BLAKE3 with 256-bit output.
pub const HASH_BLAKE3_256: u8 = 0x01;

/// Length in bytes of the binary form of a [`ContentId`].
pub const CONTENT_ID_LEN: usize = 33;

/// Names one object by the hash of its bytes.
///
/// The binary form is one hash algorithm byte followed by the digest. Protocol
/// version 1 knows one algorithm, [`HASH_BLAKE3_256`], with a 32-byte digest,
/// so every binary form is 33 bytes. The text form is the binary form in
/// lowercase hex: 66 characters, starting with `01`. Each value has exactly
/// one binary and one text form.
///
/// Two objects with the same content id have the same bytes, assuming
/// BLAKE3 is collision resistant. That is the whole integrity argument of
/// the protocol.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContentId(ContentHash);

impl ContentId {
    /// The content id of `data`.
    pub fn of(data: &[u8]) -> Self {
        Self(ContentHash::of(data))
    }

    /// Wraps a BLAKE3 hash computed elsewhere, for example with
    /// [`ws_crypto::ContentHasher`].
    pub const fn from_hash(hash: ContentHash) -> Self {
        Self(hash)
    }

    /// The BLAKE3 hash inside.
    pub const fn hash(&self) -> &ContentHash {
        &self.0
    }

    /// Parses the 33-byte binary form.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if the first byte is not
    /// [`HASH_BLAKE3_256`], and [`Error::Malformed`] if the input is not 33
    /// bytes long.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        let id = Self::read(&mut r)?;
        r.finish()?;
        Ok(id)
    }

    /// The 33-byte binary form.
    pub fn to_bytes(&self) -> [u8; CONTENT_ID_LEN] {
        // The algorithm byte, then the 32-byte digest.
        let mut out = [HASH_BLAKE3_256; CONTENT_ID_LEN];
        for (slot, byte) in out.iter_mut().skip(1).zip(self.0.as_bytes()) {
            *slot = *byte;
        }
        out
    }

    /// Parses the text form: exactly 66 lowercase hex digits.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for anything that is not 66 lowercase hex digits,
    /// and [`Error::UnsupportedAlgorithm`] for an unknown algorithm byte.
    pub fn from_text(text: &str) -> Result<Self, Error> {
        if text.len() != 2 * CONTENT_ID_LEN {
            return Err(Error::Malformed);
        }
        let bytes = decode_hex(text).ok_or(Error::Malformed)?;
        Self::from_bytes(&bytes)
    }

    /// The text form: 66 lowercase hex digits.
    pub fn to_text(&self) -> String {
        encode_hex(&self.to_bytes())
    }

    pub(crate) fn read(r: &mut Reader<'_>) -> Result<Self, Error> {
        if r.u8()? != HASH_BLAKE3_256 {
            return Err(Error::UnsupportedAlgorithm);
        }
        let digest: [u8; 32] = r.array()?;
        // A 32-byte slice always converts.
        ContentHash::from_bytes(&digest)
            .map(Self)
            .map_err(|_| Error::Malformed)
    }

    pub(crate) fn write(&self, w: &mut Writer) {
        w.bytes(&self.to_bytes());
    }
}

impl fmt::Display for ContentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_text())
    }
}

impl fmt::Debug for ContentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ContentId({})", self.to_text())
    }
}

impl FromStr for ContentId {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_text(s)
    }
}

/// Names a signing key: the BLAKE3 hash of its encoded verifying key, 32
/// bytes.
///
/// The encoded key starts with the `ws-crypto` parameter set tag, so the
/// key id also commits to the parameter set. A key id says which key signed
/// an envelope. It does not say whether that key is trusted: that is the
/// job of the key directory.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KeyId([u8; 32]);

impl KeyId {
    /// The key id of `key`.
    pub fn of(key: &VerifyingKey) -> Self {
        Self(*ContentHash::of(key.as_bytes()).as_bytes())
    }

    /// Wraps 32 bytes received from elsewhere.
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// The 32 bytes.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Debug for KeyId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "KeyId({})", encode_hex(&self.0))
    }
}

/// Names a storage provider: the [`KeyId`] of the provider's identity key.
///
/// The key directory maps a provider id to the provider's current base
/// URLs. Upload grants name their target provider with it, and manifests
/// name the locations of an object with it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProviderId([u8; 32]);

impl ProviderId {
    /// The provider id that belongs to the provider identity key `key`.
    pub fn of(key: &VerifyingKey) -> Self {
        Self(*KeyId::of(key).as_bytes())
    }

    /// Wraps 32 bytes received from elsewhere.
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// The 32 bytes.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Debug for ProviderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ProviderId({})", encode_hex(&self.0))
    }
}

/// Names an account on the hub: 16 opaque bytes the hub assigns when it
/// creates the account.
///
/// The hub never assigns an account id twice, also not after an account
/// was deleted, and should draw it from a secure random source. The id does
/// not derive from the account's root key, so it stays the same when the
/// root key changes. Section "Account ids" of `docs/protocol/identity.md`
/// gives the reasons.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AccountId([u8; 16]);

impl AccountId {
    /// Wraps 16 bytes.
    pub const fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    /// The 16 bytes.
    pub const fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

impl fmt::Debug for AccountId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AccountId({})", encode_hex(&self.0))
    }
}

/// The unique id of one upload grant, for replay protection: 16 bytes the
/// hub draws from a secure random source.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GrantId([u8; 16]);

impl GrantId {
    /// Wraps 16 bytes. The hub must draw them from a secure random source.
    pub const fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    /// The 16 bytes.
    pub const fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

impl fmt::Debug for GrantId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "GrantId({})", encode_hex(&self.0))
    }
}

/// A point in time: whole seconds since 1970-01-01 00:00:00 UTC, leap
/// seconds not counted, as in Unix time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UnixTime(u64);

impl UnixTime {
    /// The largest time. As the expires at of a manifest or the retain
    /// until of a lease it means never: such a time never passes, whatever
    /// the current time.
    pub const NEVER: Self = Self(u64::MAX);

    /// The time `secs` seconds after the epoch.
    pub const fn from_secs(secs: u64) -> Self {
        Self(secs)
    }

    /// Seconds since the epoch.
    pub const fn as_secs(self) -> u64 {
        self.0
    }

    /// This time plus `secs`, saturating at the largest value.
    pub const fn saturating_add(self, secs: u64) -> Self {
        Self(self.0.saturating_add(secs))
    }
}

/// Rejects `time` if it lies more than [`MAX_CLOCK_SKEW_SECS`] after `now`.
///
/// [`MAX_CLOCK_SKEW_SECS`]: crate::limits::MAX_CLOCK_SKEW_SECS
pub(crate) fn check_not_future(time: UnixTime, now: UnixTime) -> Result<(), Error> {
    if time > now.saturating_add(crate::limits::MAX_CLOCK_SKEW_SECS) {
        Err(Error::NotYetValid)
    } else {
        Ok(())
    }
}

/// Rejects with [`Error::Expired`] once `now` is at or after `end` plus
/// [`MAX_CLOCK_SKEW_SECS`]. [`UnixTime::NEVER`] never ends.
///
/// [`MAX_CLOCK_SKEW_SECS`]: crate::limits::MAX_CLOCK_SKEW_SECS
pub(crate) fn check_not_ended(end: UnixTime, now: UnixTime) -> Result<(), Error> {
    if end != UnixTime::NEVER && now >= end.saturating_add(crate::limits::MAX_CLOCK_SKEW_SECS) {
        Err(Error::Expired)
    } else {
        Ok(())
    }
}

pub(crate) fn encode_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for byte in bytes {
        // Writing to a String cannot fail.
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Lowercase hex only. `None` for odd lengths and any other character.
pub(crate) fn decode_hex(text: &str) -> Option<Vec<u8>> {
    fn digit(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' | b'a'..=b'f' => char::from(c)
                .to_digit(16)
                .and_then(|d| u8::try_from(d).ok()),
            _ => None,
        }
    }
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    pairs
        .iter()
        .map(|&[high, low]| Some((digit(high)? << 4) | digit(low)?))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ws_crypto::{SignatureAlgorithm, SigningKey};

    #[test]
    fn hex_is_two_lowercase_digits_per_byte() {
        assert_eq!(encode_hex(&[]), "");
        assert_eq!(encode_hex(&[0x00, 0x0f, 0xa5, 0xff]), "000fa5ff");
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(decode_hex(&encode_hex(&all)), Some(all));
    }

    #[test]
    fn content_id_text_and_binary_round_trip() {
        let id = ContentId::of(b"hello");
        let text = id.to_text();
        assert_eq!(text.len(), 66);
        assert!(text.starts_with("01"));
        assert_eq!(&text[2..], ContentHash::of(b"hello").to_hex());
        assert_eq!(ContentId::from_text(&text), Ok(id));
        assert_eq!(text.parse::<ContentId>(), Ok(id));
        assert_eq!(ContentId::from_bytes(&id.to_bytes()), Ok(id));
        assert_eq!(id.to_string(), text);
        assert_eq!(format!("{id:?}"), format!("ContentId({text})"));
        assert_eq!(ContentId::from_hash(*id.hash()), id);
    }

    #[test]
    fn content_id_rejects_bad_forms() {
        let id = ContentId::of(b"hello");
        let text = id.to_text();
        assert_eq!(
            ContentId::from_text(&text.to_uppercase()),
            Err(Error::Malformed)
        );
        assert_eq!(ContentId::from_text(&text[..64]), Err(Error::Malformed));
        assert_eq!(
            ContentId::from_text(&format!("{text}00")),
            Err(Error::Malformed)
        );
        assert_eq!(
            ContentId::from_text(&format!("02{}", &text[2..])),
            Err(Error::UnsupportedAlgorithm)
        );
        assert_eq!(ContentId::from_text("é"), Err(Error::Malformed));
        let mut bytes = id.to_bytes();
        bytes[0] = 0x02;
        assert_eq!(
            ContentId::from_bytes(&bytes),
            Err(Error::UnsupportedAlgorithm)
        );
        assert_eq!(
            ContentId::from_bytes(&id.to_bytes()[..32]),
            Err(Error::Malformed)
        );
        assert_eq!(ContentId::from_bytes(&[]), Err(Error::Malformed));
        let mut long = id.to_bytes().to_vec();
        long.push(0);
        assert_eq!(ContentId::from_bytes(&long), Err(Error::Malformed));
    }

    #[test]
    fn key_id_is_hash_of_encoded_key() {
        let key = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &[1; 32]);
        let id = KeyId::of(key.verifying_key());
        assert_eq!(
            id.as_bytes(),
            ContentHash::of(key.verifying_key().as_bytes()).as_bytes()
        );
        assert_eq!(
            ProviderId::of(key.verifying_key()).as_bytes(),
            id.as_bytes()
        );
        let other = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &[2; 32]);
        assert_ne!(KeyId::of(other.verifying_key()), id);
    }

    #[test]
    fn hex_helpers() {
        assert_eq!(encode_hex(&[0x00, 0xab, 0xff]), "00abff");
        assert_eq!(decode_hex("00abff"), Some(vec![0x00, 0xab, 0xff]));
        assert_eq!(decode_hex("0"), None);
        assert_eq!(decode_hex("AB"), None);
        assert_eq!(decode_hex("zz"), None);
        assert_eq!(decode_hex(""), Some(vec![]));
    }

    #[test]
    fn not_future_allows_the_skew_and_no_more() {
        let now = UnixTime::from_secs(1000);
        assert_eq!(check_not_future(UnixTime::from_secs(1300), now), Ok(()));
        assert_eq!(
            check_not_future(UnixTime::from_secs(1301), now),
            Err(Error::NotYetValid)
        );
        assert_eq!(check_not_future(UnixTime::from_secs(0), now), Ok(()));
        let end = UnixTime::from_secs(u64::MAX);
        assert_eq!(check_not_future(end, end), Ok(()));
    }

    #[test]
    fn not_ended_allows_the_skew_and_no_more() {
        let end = UnixTime::from_secs(1000);
        assert_eq!(check_not_ended(end, UnixTime::from_secs(0)), Ok(()));
        assert_eq!(check_not_ended(end, UnixTime::from_secs(1299)), Ok(()));
        assert_eq!(
            check_not_ended(end, UnixTime::from_secs(1300)),
            Err(Error::Expired)
        );
        // Near the top of the range the sum saturates, and only NEVER is
        // exempt from ending.
        let late = UnixTime::from_secs(u64::MAX - 1);
        assert_eq!(check_not_ended(late, late), Ok(()));
        assert_eq!(check_not_ended(late, UnixTime::NEVER), Err(Error::Expired));
        assert_eq!(check_not_ended(UnixTime::NEVER, UnixTime::NEVER), Ok(()));
        assert_eq!(UnixTime::NEVER.as_secs(), u64::MAX);
    }

    #[test]
    fn unix_time_saturates() {
        assert_eq!(
            UnixTime::from_secs(u64::MAX).saturating_add(1).as_secs(),
            u64::MAX
        );
        assert_eq!(UnixTime::from_secs(5).saturating_add(3).as_secs(), 8);
    }

    #[test]
    fn debug_output_is_hex() {
        assert_eq!(
            format!("{:?}", AccountId::from_bytes([0xab; 16])),
            format!("AccountId({})", "ab".repeat(16))
        );
        assert_eq!(
            format!("{:?}", GrantId::from_bytes([1; 16])),
            format!("GrantId({})", "01".repeat(16))
        );
        assert_eq!(
            format!("{:?}", KeyId::from_bytes([2; 32])),
            format!("KeyId({})", "02".repeat(32))
        );
        assert_eq!(
            format!("{:?}", ProviderId::from_bytes([3; 32])),
            format!("ProviderId({})", "03".repeat(32))
        );
    }
}
