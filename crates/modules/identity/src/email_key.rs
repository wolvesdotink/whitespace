//! The key of the hub that seals email addresses, finds them again and makes
//! codes, and the address itself: section 7 of
//! `docs/decisions/0016-sign-in.md`.

use std::fmt;

use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq as _;
use url::Host;
use utoipa::ToSchema;
use ws_crypto::{ContentHash, SymmetricKey, derive_key, keyed_hash};
use ws_protocol::AccountId;
use ws_protocol::identity::RECOVERY_SALT_LEN;

use crate::text;

/// The longest address, in bytes (RFC 5321, section 4.5.3.1.3).
pub(crate) const MAX_ADDRESS: usize = 254;
/// The longest part before the `@`, in bytes (RFC 5321, section 4.5.3.1.1).
const MAX_LOCAL: usize = 64;
/// What is sealed of any address: its language, its length and its bytes, then
/// zeros. So the length of the sealed value says nothing.
const PADDED: usize = MAX_ADDRESS + 2;
/// The length of the id of a code, of a mail and of a stored address.
pub(crate) const ID_LEN: usize = 16;

/// The language of the mails to an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub enum Language {
    /// English.
    #[serde(rename = "en")]
    English,
    /// German.
    #[serde(rename = "de")]
    German,
}

/// An email address as somebody typed it, with the language of its mails.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Address {
    typed: String,
    domain: String,
    language: Language,
}

/// Never the address: a test of a failure would print it, and a log too.
impl fmt::Debug for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Address")
    }
}

impl Address {
    /// `typed`, if a mail can go to it. The part before the `@` is a dot-atom
    /// of RFC 5322, without quotes. The domain has a dot, and may be written in
    /// any script.
    pub(crate) fn read(typed: &str, language: Language) -> Option<Self> {
        let (local, domain) = typed.rsplit_once('@')?;
        let plain = |b: u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-/=?^_`{|}~".contains(&b);
        let atoms = local
            .split('.')
            .all(|atom| !atom.is_empty() && atom.bytes().all(plain));
        if typed.len() > MAX_ADDRESS || local.len() > MAX_LOCAL || !atoms || domain.contains('%') {
            return None;
        }
        let Ok(Host::Domain(ascii)) = Host::parse(domain) else {
            return None;
        };
        // RFC 5321, section 4.1.2. The URL parser takes more, and the sender of
        // the mails would then refuse what a person was told is on its way.
        let named = ascii.contains('.') && ascii.split('.').all(is_label);
        (named && local.len() + 1 + ascii.len() <= MAX_ADDRESS).then(|| Self {
            typed: typed.to_owned(),
            domain: ascii,
            language,
        })
    }

    pub(crate) fn typed(&self) -> &str {
        &self.typed
    }

    pub(crate) fn language(&self) -> Language {
        self.language
    }

    /// The address as a mail server takes it, with the domain in ASCII.
    pub(crate) fn sent_to(&self) -> String {
        let (local, _) = self.typed.rsplit_once('@').unwrap_or_default();
        format!("{local}@{}", self.domain)
    }
}

/// Whether `label` is a part of a domain between two dots.
fn is_label(label: &str) -> bool {
    let plain = label
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let ends = label.starts_with('-') || label.ends_with('-');
    (1..=63).contains(&label.len()) && plain && !ends
}

/// What a code is good for. One for something never counts for the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Purpose {
    /// To confirm the address of an account.
    Confirm,
    /// To begin the way back into an account.
    WayBack,
    /// For the last step of one.
    Finish,
}

/// The one key of the hub for email addresses, as the four that follow from
/// it. The hub keeps it beside its other keys and never in the database:
/// without it every stored address is lost, and with it and the database
/// everybody can read them.
pub struct EmailKey {
    seal: SymmetricKey,
    search: SymmetricKey,
    codes: SymmetricKey,
    stops: SymmetricKey,
}

impl fmt::Debug for EmailKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("EmailKey")
    }
}

/// To which row and which account a sealed address belongs. It opens for no
/// other: whoever can write to the database could otherwise give somebody's
/// address to an account of their own, and read it there.
pub(crate) fn bound_to(account: Option<&AccountId>, id: &[u8; ID_LEN]) -> [u8; 32] {
    let mut bytes = id.to_vec();
    if let Some(account) = account {
        bytes.extend_from_slice(account.as_bytes());
    }
    *ContentHash::of(&bytes).as_bytes()
}

impl EmailKey {
    /// The keys that follow from 32 random bytes.
    pub fn from_random_bytes(bytes: &[u8; 32]) -> Self {
        Self {
            seal: derive_key("whitespace/hub/email/v1/seal", &[bytes]),
            search: derive_key("whitespace/hub/email/v1/search", &[bytes]),
            codes: derive_key("whitespace/hub/email/v1/code", &[bytes]),
            stops: derive_key("whitespace/hub/email/v1/stop", &[bytes]),
        }
    }

    /// By what the hub finds `address` again, whatever its case.
    pub(crate) fn search(&self, address: &Address) -> [u8; 32] {
        keyed_hash(
            &self.search,
            address.sent_to().to_ascii_lowercase().as_bytes(),
        )
    }

    /// `None` if the random source failed.
    pub(crate) fn seal(&self, address: &Address, bound_to: &[u8; 32]) -> Option<Vec<u8>> {
        let mut plain = Vec::with_capacity(PADDED);
        plain.push(match address.language {
            Language::English => 0,
            Language::German => 1,
        });
        plain.push(u8::try_from(address.typed.len()).ok()?);
        plain.extend_from_slice(address.typed.as_bytes());
        plain.resize(PADDED, 0);
        self.seal.seal(&plain, bound_to).ok()
    }

    /// `None` if `sealed` belongs elsewhere or to another key.
    pub(crate) fn open(&self, sealed: &[u8], bound_to: &[u8]) -> Option<Address> {
        let plain = self.seal.open(sealed, bound_to).ok()?;
        let (&language, rest) = plain.split_first()?;
        let (&len, rest) = rest.split_first()?;
        let typed = std::str::from_utf8(rest.get(..usize::from(len))?).ok()?;
        let language = match language {
            0 => Language::English,
            1 => Language::German,
            _ => return None,
        };
        Address::read(typed, language)
    }

    /// `None` if the random source failed.
    pub(crate) fn seal_salt(&self, salt: &[u8], bound_to: &[u8; 32]) -> Option<Vec<u8>> {
        self.seal.seal(salt, bound_to).ok()
    }

    /// `None` if `sealed` belongs elsewhere or to another key.
    pub(crate) fn open_salt(
        &self,
        sealed: &[u8],
        bound_to: &[u8],
    ) -> Option<[u8; RECOVERY_SALT_LEN]> {
        let salt = self.seal.open(sealed, bound_to).ok()?;
        salt.as_slice().try_into().ok()
    }

    /// The 8 digits that go out for the row `id`. The hub stores them nowhere:
    /// whoever reads the table could try all of them against a hash.
    pub(crate) fn code(&self, purpose: Purpose, id: &[u8; ID_LEN]) -> String {
        let purpose = match purpose {
            Purpose::Confirm => 0,
            Purpose::WayBack => 1,
            Purpose::Finish => 2,
        };
        let mut row = vec![purpose];
        row.extend_from_slice(id);
        let hash = keyed_hash(&self.codes, &row);
        let number = hash
            .iter()
            .take(8)
            .fold(0u64, |n, byte| (n << 8) | u64::from(*byte));
        format!("{:08}", number % 100_000_000)
    }

    /// Whether `given` is the code for `purpose` of the row `id`. How long this
    /// takes says nothing about the digits.
    pub(crate) fn is_code(&self, given: &str, purpose: Purpose, id: &[u8; ID_LEN]) -> bool {
        self.code(purpose, id)
            .as_bytes()
            .ct_eq(given.as_bytes())
            .into()
    }

    /// What the link in a mail holds that stops the attempt `id`. No table
    /// holds it, so a stolen one stops nothing.
    pub(crate) fn stop_token(&self, id: &[u8; ID_LEN]) -> String {
        let mut token = id.to_vec();
        token.extend_from_slice(&keyed_hash(&self.stops, id));
        text::base64(&token)
    }

    /// The attempt that `token` stops, or `None` if the hub never made it.
    pub(crate) fn stops(&self, token: &str) -> Option<[u8; ID_LEN]> {
        let bytes = text::parse_base64(token)?;
        let (id, proof) = bytes.split_first_chunk::<ID_LEN>()?;
        let right: bool = keyed_hash(&self.stops, id).ct_eq(proof).into();
        right.then_some(*id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(typed: &str) -> Option<Address> {
        Address::read(typed, Language::German)
    }

    #[test]
    fn takes_addresses_that_a_mail_can_go_to() {
        for (typed, sent_to) in [
            ("Mira+north@Mail.Example", "Mira+north@mail.example"),
            ("m@b\u{fc}cher.example", "m@xn--bcher-kva.example"),
        ] {
            let address = read(typed).unwrap();
            assert_eq!((address.typed(), &*address.sent_to()), (typed, sent_to));
        }
        let long = format!("{}@mail.example", "a".repeat(65));
        let label = format!("mira@{}.example", "a".repeat(64));
        for typed in [
            "",
            "mira",
            "@mail.example",
            "mira@",
            "mira@mail",
            "mira@127.0.0.1",
            "mi ra@mail.example",
            "mira.@mail.example",
            "\"mira\"@mail.example",
            "m\u{ef}ra@mail.example",
            "mira@mail.example\r\nBcc: x@mail.example",
            "mira@mail.example.",
            "mira@my_mail.example",
            "mira@-mail.example",
            "mira@mail-.example",
            &label,
            "mira@m%61il.example",
            "Mira <mira@mail.example>",
            &long,
        ] {
            assert!(read(typed).is_none(), "{typed:?}");
        }
    }

    #[test]
    fn a_sealed_address_opens_only_for_its_row_and_shows_no_length() {
        let (key, other) = (
            EmailKey::from_random_bytes(&[1; 32]),
            EmailKey::from_random_bytes(&[2; 32]),
        );
        let [mira, noah] = [[1; 16], [2; 16]].map(AccountId::from_bytes);
        let row = bound_to(Some(&mira), &[7; 16]);
        let (short, long) = (
            read("m@mail.example").unwrap(),
            read("mira.north@mail.example").unwrap(),
        );
        let sealed = key.seal(&short, &row).unwrap();
        assert_eq!(key.open(&sealed, &row), Some(short));
        assert_eq!(key.open(&sealed, &bound_to(Some(&noah), &[7; 16])), None);
        assert_eq!(key.open(&sealed, &bound_to(None, &[7; 16])), None);
        assert_eq!(other.open(&sealed, &row), None);
        assert_eq!(key.seal(&long, &row).unwrap().len(), sealed.len());
    }

    #[test]
    fn a_code_is_for_one_row_and_one_purpose() {
        let key = EmailKey::from_random_bytes(&[1; 32]);
        let code = key.code(Purpose::Confirm, &[7; 16]);
        assert!(
            code.len() == 8 && code.bytes().all(|b| b.is_ascii_digit()),
            "{code}"
        );
        assert_eq!(code, key.code(Purpose::Confirm, &[7; 16]));
        for other in [Purpose::WayBack, Purpose::Finish] {
            assert_ne!(code, key.code(other, &[7; 16]));
        }
        let begins = key.code(Purpose::WayBack, &[7; 16]);
        assert_ne!(begins, key.code(Purpose::Finish, &[7; 16]));
        assert_ne!(code, key.code(Purpose::Confirm, &[8; 16]));
    }
}
