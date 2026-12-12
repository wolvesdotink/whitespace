//! Provider entries: a storage provider's identity key and addresses.

use ws_crypto::{SigningKey, VerifyingKey};

use crate::{
    Error, ProviderId, UnixTime,
    codec::{Reader, Writer, narrow},
    directory::{HUB_WORKING_KEY_ALGORITHM, HubKeyRole, HubKeyring, check_fresh, read_working_key},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    ids::check_not_future,
    limits::{MAX_PROVIDER_ADDRESS_LEN, MAX_PROVIDER_ADDRESSES},
    object::{Extension, normalize_extensions, read_extensions, write_extensions},
};

/// The provider entry payload version this crate reads and writes.
pub const PROVIDER_ENTRY_VERSION: u8 = 1;

/// The directory states a storage provider's identity key and its current
/// addresses. Structure type 51, signed by the hub directory key. Section
/// 9 of the specification.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ProviderEntry {
    identity_key: VerifyingKey,
    answered_at: UnixTime,
    addresses: Vec<String>,
    extensions: Vec<Extension>,
}

/// A provider entry envelope that has not been verified.
pub type SignedProviderEntry = Signed<ProviderEntry>;

/// A provider entry whose signature, provider and times have been
/// verified.
pub type VerifiedProviderEntry = Verified<ProviderEntry>;

/// Checks one address: printable ASCII without `?`, `#` or `@`, starting
/// with `https://` or `http://`, then a host, and not ending with `/`.
fn check_address(address: &[u8]) -> Result<(), Error> {
    let rest = address
        .strip_prefix(b"https://")
        .or_else(|| address.strip_prefix(b"http://"))
        .ok_or(Error::Malformed)?;
    let printable = address
        .iter()
        .all(|&b| (0x21..=0x7e).contains(&b) && !matches!(b, b'?' | b'#' | b'@'));
    if !printable || rest.is_empty() || rest[0] == b'/' || address.ends_with(b"/") {
        return Err(Error::Malformed);
    }
    Ok(())
}

fn check_addresses(addresses: &[String]) -> Result<(), Error> {
    if addresses.is_empty() {
        return Err(Error::Malformed);
    }
    if addresses.len() > MAX_PROVIDER_ADDRESSES {
        return Err(Error::OverLimit);
    }
    for (i, a) in addresses.iter().enumerate() {
        if a.is_empty() {
            return Err(Error::Malformed);
        }
        if a.len() > MAX_PROVIDER_ADDRESS_LEN {
            return Err(Error::OverLimit);
        }
        check_address(a.as_bytes())?;
        if addresses[..i].contains(a) {
            return Err(Error::Malformed);
        }
    }
    Ok(())
}

impl ProviderEntry {
    /// Builds an entry with no extensions. `addresses` are base URLs, in
    /// order of preference.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `identity_key` is not ML-DSA-65,
    /// [`Error::OverLimit`] for more than [`MAX_PROVIDER_ADDRESSES`]
    /// addresses or one longer than [`MAX_PROVIDER_ADDRESS_LEN`], and
    /// [`Error::Malformed`] for no address, an address that breaks the
    /// rules of section 9 of the specification, or one listed twice.
    pub fn new(
        identity_key: &VerifyingKey,
        answered_at: UnixTime,
        addresses: Vec<String>,
    ) -> Result<Self, Error> {
        if identity_key.algorithm() != HUB_WORKING_KEY_ALGORITHM {
            return Err(Error::UnsupportedAlgorithm);
        }
        check_addresses(&addresses)?;
        Ok(Self {
            identity_key: identity_key.clone(),
            answered_at,
            addresses,
            extensions: Vec::new(),
        })
    }

    /// Replaces the extensions of the entry.
    ///
    /// # Errors
    ///
    /// As for [`ObjectEntry::with_extensions`](crate::ObjectEntry::with_extensions).
    pub fn with_extensions(mut self, extensions: Vec<Extension>) -> Result<Self, Error> {
        self.extensions = normalize_extensions(extensions)?;
        Ok(self)
    }

    /// The provider id: the key id of the identity key.
    pub fn provider(&self) -> ProviderId {
        ProviderId::of(&self.identity_key)
    }

    /// The provider's identity key.
    pub fn identity_key(&self) -> &VerifyingKey {
        &self.identity_key
    }

    /// When the hub signed the entry, by its clock.
    pub fn answered_at(&self) -> UnixTime {
        self.answered_at
    }

    /// The provider's base URLs, in order of preference.
    pub fn addresses(&self) -> &[String] {
        &self.addresses
    }

    /// The extensions, sorted by type.
    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }

    /// The unsigned payload bytes, as they appear inside the envelope.
    ///
    /// # Errors
    ///
    /// [`Error::OverLimit`] if the payload is longer than
    /// [`MAX_PAYLOAD_LEN`](crate::limits::MAX_PAYLOAD_LEN).
    pub fn to_payload_bytes(&self) -> Result<Vec<u8>, Error> {
        envelope::payload_bytes(self)
    }

    /// Signs the entry with the hub directory key.
    ///
    /// # Errors
    ///
    /// As for [`KeyStanding::sign`](super::KeyStanding::sign).
    pub fn sign(&self, directory_key: &SigningKey) -> Result<SignedProviderEntry, Error> {
        envelope::sign(self, directory_key)
    }
}

impl Sealed for ProviderEntry {}

impl Codec for ProviderEntry {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(PROVIDER_ENTRY_VERSION);
        w.bytes(self.provider().as_bytes());
        w.bytes(self.identity_key.as_bytes());
        w.u64(self.answered_at.as_secs());
        w.u8(narrow(self.addresses.len())?);
        for a in &self.addresses {
            w.u16(narrow(a.len())?);
            w.bytes(a.as_bytes());
        }
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != PROVIDER_ENTRY_VERSION {
            return Err(Error::UnknownVersion);
        }
        let provider = ProviderId::from_bytes(r.array()?);
        let identity_key = read_working_key(&mut r)?;
        if ProviderId::of(&identity_key) != provider {
            return Err(Error::Malformed);
        }
        let answered_at = UnixTime::from_secs(r.u64()?);
        let count = usize::from(r.u8()?);
        if count == 0 {
            return Err(Error::Malformed);
        }
        if count > MAX_PROVIDER_ADDRESSES {
            return Err(Error::OverLimit);
        }
        let mut addresses: Vec<String> = Vec::with_capacity(count);
        for _ in 0..count {
            let len = usize::from(r.u16()?);
            if len == 0 {
                return Err(Error::Malformed);
            }
            if len > MAX_PROVIDER_ADDRESS_LEN {
                return Err(Error::OverLimit);
            }
            let bytes = r.bytes(len)?;
            check_address(bytes)?;
            // check_address admits printable ASCII only.
            let address = String::from_utf8(bytes.to_vec()).map_err(|_| Error::Malformed)?;
            if addresses.contains(&address) {
                return Err(Error::Malformed);
            }
            addresses.push(address);
        }
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            identity_key,
            answered_at,
            addresses,
            extensions,
        })
    }
}

impl Structure for ProviderEntry {
    const STRUCTURE_TYPE: StructureType = StructureType::ProviderEntry;
}

impl Signed<ProviderEntry> {
    /// Verifies the entry with the hub directory key that `keyring` lists
    /// under its signer key id, checks that it is the entry of `provider`,
    /// and checks its times at `now`. Section 11.5 of the specification.
    ///
    /// # Errors
    ///
    /// In this order: [`Error::WrongStructureType`],
    /// [`Error::UnsupportedAlgorithm`], [`Error::WrongSigner`] if `keyring`
    /// holds no usable hub directory key with the signer key id,
    /// [`Error::BadSignature`], the payload errors, [`Error::WrongSigner`]
    /// if the directory key was retired at or before the answered at,
    /// [`Error::WrongProvider`] if the entry is for another provider,
    /// [`Error::NotYetValid`], and [`Error::Expired`] past the freshness
    /// bound.
    pub fn verify(
        &self,
        keyring: &HubKeyring,
        provider: &ProviderId,
        now: UnixTime,
    ) -> Result<VerifiedProviderEntry, Error> {
        let signer = keyring.usable(HubKeyRole::Directory, &self.signer_key_id(), now);
        let entry: ProviderEntry = envelope::open_with(self, signer.map(|s| s.key()))?;
        signer?.check_answered(entry.answered_at)?;
        if entry.provider() != *provider {
            return Err(Error::WrongProvider);
        }
        check_not_future(entry.answered_at, now)?;
        check_fresh(entry.answered_at, now)?;
        Ok(Verified::new(self.clone(), entry))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_rules() {
        for good in [
            "https://media.example.org",
            "https://example.org/whitespace",
            "http://127.0.0.1:8080",
            "https://h",
        ] {
            assert_eq!(check_address(good.as_bytes()), Ok(()), "{good}");
        }
        for bad in [
            "ftp://example.org",
            "https://",
            "https:///path",
            "https://example.org/",
            "https://example.org?x",
            "https://example.org#x",
            "https://user@example.org",
            "https://exa mple.org",
            "HTTPS://example.org",
        ] {
            assert_eq!(
                check_address(bad.as_bytes()),
                Err(Error::Malformed),
                "{bad}"
            );
        }
    }
}
