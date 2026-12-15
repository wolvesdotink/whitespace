//! What the hub configures for the directory: the directory key and the
//! providers it answers for.

use std::collections::BTreeSet;
use std::fmt;
use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use ws_crypto::{ContentHash, SIGNING_SEED_LEN, SignatureAlgorithm, SigningKey, VerifyingKey};
use ws_protocol::directory::{HUB_WORKING_KEY_ALGORITHM, ProviderEntry};
use ws_protocol::{KeyId, ProviderId, UnixTime};
use zeroize::Zeroizing;

/// The hub directory key: the ML-DSA-65 key that signs key standing
/// answers, root key statements and provider entries (section 6.1 of
/// `docs/protocol/directory.md`).
///
/// The key comes from a 32-byte seed, the seed of FIPS 204 key generation.
/// The seed is the secret: whoever holds it can sign answers in the hub's
/// name. Neither `Debug` nor any error of this crate shows it, and its
/// memory is cleared when the key is dropped.
pub struct DirectoryKey {
    key: SigningKey,
    key_id: KeyId,
}

impl DirectoryKey {
    /// The ML-DSA-65 key that `seed` generates.
    pub fn from_seed(seed: &[u8; SIGNING_SEED_LEN]) -> Self {
        let key = SigningKey::from_random_seed(HUB_WORKING_KEY_ALGORITHM, seed);
        let key_id = KeyId::of(key.verifying_key());
        Self { key, key_id }
    }

    /// The key of a seed written as 64 lowercase hex digits, or `None` if
    /// `text` is not that.
    pub fn from_seed_hex(text: &str) -> Option<Self> {
        let mut seed = Zeroizing::new([0u8; SIGNING_SEED_LEN]);
        parse_hex_into(text.as_bytes(), &mut seed).then(|| Self::from_seed(&seed))
    }

    /// A key from a fresh random seed. For tests and local development.
    ///
    /// # Errors
    ///
    /// If the system's random source fails.
    pub fn generate() -> Result<Self, ws_crypto::Error> {
        let seed = Zeroizing::new(ws_crypto::random_bytes::<SIGNING_SEED_LEN>()?);
        Ok(Self::from_seed(&seed))
    }

    /// The verifying key.
    pub fn verifying_key(&self) -> &VerifyingKey {
        self.key.verifying_key()
    }

    /// The key id of the verifying key.
    pub fn key_id(&self) -> KeyId {
        self.key_id
    }

    pub(crate) fn signing_key(&self) -> &SigningKey {
        &self.key
    }
}

impl fmt::Debug for DirectoryKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DirectoryKey")
            .field("key_id", &crate::text::hex(self.key_id.as_bytes()))
            .finish_non_exhaustive()
    }
}

/// Parses exactly `2 * N` lowercase hex digits into `N` bytes.
pub(crate) fn parse_hex<const N: usize>(text: &[u8]) -> Option<[u8; N]> {
    let mut out = [0u8; N];
    parse_hex_into(text, &mut out).then_some(out)
}

/// Parses exactly `2 * N` lowercase hex digits into `out`, in place, and
/// returns whether `text` was that. A seed decodes into memory the caller
/// clears, with no copy on the way, also when the text is malformed.
pub(crate) fn parse_hex_into<const N: usize>(text: &[u8], out: &mut [u8; N]) -> bool {
    fn digit(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            _ => None,
        }
    }
    if text.len() != 2 * N {
        return false;
    }
    let (pairs, _) = text.as_chunks::<2>();
    for (byte, &[high, low]) in out.iter_mut().zip(pairs) {
        match (digit(high), digit(low)) {
            (Some(high), Some(low)) => *byte = (high << 4) | low,
            _ => return false,
        }
    }
    true
}

/// A storage provider the hub answers for: its identity key and its
/// addresses, in order of preference (section 9 of
/// `docs/protocol/directory.md`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderSetting {
    identity_key: VerifyingKey,
    addresses: Vec<String>,
    digest: [u8; 32],
}

impl ProviderSetting {
    /// A provider with `identity_key` at `addresses`.
    ///
    /// # Errors
    ///
    /// What [`ProviderEntry::new`] refuses, as its protocol code: a key
    /// that is not ML-DSA-65 (`unsupported_algorithm`), no address or one
    /// outside the syntax of section 9.3 or listed twice (`malformed`), or
    /// more than four addresses or one longer than 2048 bytes
    /// (`over_limit`).
    pub fn new(identity_key: VerifyingKey, addresses: Vec<String>) -> Result<Self, &'static str> {
        let entry = ProviderEntry::new(&identity_key, UnixTime::from_secs(0), addresses.clone())
            .map_err(|err| err.code())?;
        // What an entry states besides its time, in the protocol's own
        // encoding, so that two settings with the same digest give the
        // same entry.
        let payload = entry.to_payload_bytes().map_err(|err| err.code())?;
        Ok(Self {
            identity_key,
            addresses,
            digest: *ContentHash::of(&payload).as_bytes(),
        })
    }

    /// The provider id, the key id of the identity key.
    pub fn provider(&self) -> ProviderId {
        ProviderId::of(&self.identity_key)
    }

    /// The identity key.
    pub fn identity_key(&self) -> &VerifyingKey {
        &self.identity_key
    }

    /// The addresses, in order of preference.
    pub fn addresses(&self) -> &[String] {
        &self.addresses
    }

    /// The BLAKE3 hash of what an entry for this setting states besides
    /// its time.
    pub(crate) fn digest(&self) -> &[u8; 32] {
        &self.digest
    }
}

/// Why the provider settings do not hold up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderError(pub String);

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ProviderError {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProvidersFile {
    providers: Vec<ProviderJson>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProviderJson {
    identity_key: String,
    addresses: Vec<String>,
}

/// Parses the providers file:
///
/// ```json
/// {"providers": [{"identity_key": "<base64url>", "addresses": ["https://media.example"]}]}
/// ```
///
/// `identity_key` is the encoded ML-DSA-65 verifying key in base64url
/// without padding. Each provider must hold up by
/// [`ProviderSetting::new`], and no provider may be listed twice.
///
/// # Errors
///
/// A [`ProviderError`] that names the provider by its place in the list
/// and says what is wrong.
pub fn parse_providers(json: &[u8]) -> Result<Vec<ProviderSetting>, ProviderError> {
    let file: ProvidersFile = serde_json::from_slice(json).map_err(|err| {
        ProviderError(format!(
            "is not a JSON object {{\"providers\": [{{\"identity_key\", \"addresses\"}}]}}: {err}"
        ))
    })?;
    let mut seen = BTreeSet::new();
    let mut settings = Vec::with_capacity(file.providers.len());
    for (index, provider) in file.providers.into_iter().enumerate() {
        let key = URL_SAFE_NO_PAD
            .decode(&provider.identity_key)
            .ok()
            .and_then(|bytes| VerifyingKey::from_bytes(&bytes).ok())
            .filter(|key| key.algorithm() == SignatureAlgorithm::MlDsa65)
            .ok_or_else(|| {
                ProviderError(format!(
                    "provider {index}: identity_key is not an encoded ML-DSA-65 verifying key in \
                     base64url without padding"
                ))
            })?;
        let setting = ProviderSetting::new(key, provider.addresses).map_err(|code| {
            ProviderError(format!(
                "provider {index}: the addresses are refused with {code}: give 1 to 4 base URLs \
                 by section 9.3 of the directory protocol, none twice"
            ))
        })?;
        if !seen.insert(*setting.provider().as_bytes()) {
            return Err(ProviderError(format!(
                "provider {index}: the provider {} is listed twice",
                crate::text::hex(setting.provider().as_bytes())
            )));
        }
        settings.push(setting);
    }
    Ok(settings)
}

/// The largest providers file the hub reads: 1 MiB, far more than the
/// entries of many providers take.
pub const MAX_PROVIDERS_FILE_LEN: usize = 1024 * 1024;

/// Reads and parses the providers file at `path`, a regular file of at
/// most [`MAX_PROVIDERS_FILE_LEN`] bytes, see [`parse_providers`].
///
/// # Errors
///
/// A [`ProviderError`] that names the file.
pub fn read_providers(path: &Path) -> Result<Vec<ProviderSetting>, ProviderError> {
    let bytes = crate::keys::read_bounded(path, MAX_PROVIDERS_FILE_LEN)
        .map_err(|err| ProviderError(err.to_string()))?;
    parse_providers(&bytes).map_err(|err| ProviderError(format!("{}: {err}", path.display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(seed: u8) -> VerifyingKey {
        SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &[seed; 32])
            .verifying_key()
            .clone()
    }

    fn json(entries: &[(u8, &[&str])]) -> String {
        let providers: Vec<String> = entries
            .iter()
            .map(|(seed, addresses)| {
                format!(
                    r#"{{"identity_key":"{}","addresses":{}}}"#,
                    URL_SAFE_NO_PAD.encode(identity(*seed).as_bytes()),
                    serde_json::to_string(addresses).unwrap_or_default()
                )
            })
            .collect();
        format!(r#"{{"providers":[{}]}}"#, providers.join(","))
    }

    #[test]
    fn a_seed_gives_one_key_and_debug_hides_it() {
        let seed = "0d".repeat(32);
        let a = DirectoryKey::from_seed_hex(&seed).unwrap_or_else(|| panic!("seed"));
        assert_eq!(a.key_id(), DirectoryKey::from_seed(&[0x0d; 32]).key_id());
        assert!(!format!("{a:?}").contains(&seed));
        for bad in [
            "0D".repeat(32),
            "0d".repeat(31),
            "0d".repeat(33),
            String::new(),
        ] {
            assert!(DirectoryKey::from_seed_hex(&bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn the_providers_file_is_read_and_checked() {
        let none = parse_providers(br#"{"providers":[]}"#).unwrap_or_else(|err| panic!("{err}"));
        assert!(none.is_empty());
        let two = parse_providers(
            json(&[
                (1, &["https://a.example"]),
                (2, &["https://b.example", "https://c.example"]),
            ])
            .as_bytes(),
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(two.len(), 2);
        assert_eq!(
            two[1].addresses(),
            ["https://b.example", "https://c.example"]
        );
        assert_eq!(two[0].provider(), ProviderId::of(&identity(1)));

        let refused = |text: &str| parse_providers(text.as_bytes()).err().map(|e| e.0);
        // A provider listed twice, with the same or other addresses.
        let twice = refused(&json(&[
            (1, &["https://a.example"]),
            (1, &["https://b.example"]),
        ]))
        .unwrap_or_default();
        assert!(twice.starts_with("provider 1: the provider ") && twice.contains("listed twice"));
        // Four addresses are the most; five are refused.
        let four: &[&str] = &[
            "https://a.example",
            "https://b.example",
            "https://c.example",
            "https://d.example",
        ];
        assert!(refused(&json(&[(1, four)])).is_none());
        let five: &[&str] = &[
            "https://a.example",
            "https://b.example",
            "https://c.example",
            "https://d.example",
            "https://e.example",
        ];
        assert!(
            refused(&json(&[(1, five)]))
                .unwrap_or_default()
                .contains("over_limit")
        );
        // No address, one twice, and unknown members.
        assert!(
            refused(&json(&[(1, &[])]))
                .unwrap_or_default()
                .contains("malformed")
        );
        assert!(
            refused(&json(&[(1, &["https://a.example", "https://a.example"])]))
                .unwrap_or_default()
                .contains("malformed")
        );
        assert!(refused(r#"{"providers":[],"extra":1}"#).is_some());
        // A root key is not an identity key.
        let root = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa87, &[1; 32]);
        let text = format!(
            r#"{{"providers":[{{"identity_key":"{}","addresses":["https://a.example"]}}]}}"#,
            URL_SAFE_NO_PAD.encode(root.verifying_key().as_bytes())
        );
        assert!(refused(&text).unwrap_or_default().contains("ML-DSA-65"));
    }
}
