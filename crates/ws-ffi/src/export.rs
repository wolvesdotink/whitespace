//! The device's half of the sealed account export (identity section 10.9).

use core::fmt;
use std::sync::{Mutex, PoisonError};

use ws_crypto::{DecapsulationKey, VerifyingKey};
use ws_protocol::directory::HubKeyring;
use ws_protocol::identity::{
    EXPORT_KEM_ALGORITHM, ExpectedExport, ExportOpenError, RequestSignature, open_sealed_export,
    request_id,
};
use ws_protocol::{AccountId, UnixTime};
use zeroize::Zeroizing;

use crate::encoding::{self, base64url, hex};
use crate::error::{ErrorCode, Result};

/// One export request of one account at one hub: a fresh ML-KEM-1024 key
/// pair whose public half goes into the request body, and whose private
/// half opens the answer once.
///
/// Section 10.9 asks for a new key pair per request, and for the device to
/// accept at most one result for a request and then discard the key. So
/// [`open`](Self::open) drops the key on its first call, whether the export
/// opens or not; a second call fails with
/// [`InvalidInput`](ErrorCode::InvalidInput). A failed export needs a new
/// request, and so a new `ExportRequest`.
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct ExportRequest {
    account: AccountId,
    hub_root_key: VerifyingKey,
    encapsulation_key: Vec<u8>,
    // A lock, not `&mut self`: binding generators hand out shared handles.
    key: Mutex<Option<DecapsulationKey>>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ExportRequest {
    /// A new key pair from the platform's secure random source, for the
    /// export of `account` from the hub whose root key is `hub_root_key`.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for an account that is not
    /// 16 bytes or a hub root key that does not decode,
    /// [`UnsupportedAlgorithm`](ErrorCode::UnsupportedAlgorithm) for a hub
    /// root key that is not ML-DSA-87, and
    /// [`Randomness`](ErrorCode::Randomness).
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn generate(account: &[u8], hub_root_key: &[u8]) -> Result<Self> {
        let account = encoding::account(account)?;
        let hub_root_key = encoding::hub_root_key(hub_root_key)?;
        let key = DecapsulationKey::generate(EXPORT_KEM_ALGORITHM)?;
        Ok(Self {
            account,
            hub_root_key,
            encapsulation_key: key.encapsulation_key().as_bytes().to_vec(),
            key: Mutex::new(Some(key)),
        })
    }

    /// The JSON body of `POST /identity/accounts/{account}/export`:
    /// `{"recipient_key":"<base64url>"}`, the encoded encapsulation key.
    /// Sign the request with the session of the account, and keep the
    /// value of its `Whitespace-Signature` header for [`open`](Self::open).
    pub fn body(&self) -> String {
        format!(
            "{{\"recipient_key\":\"{}\"}}",
            base64url(&self.encapsulation_key)
        )
    }
}

// Not for bindings: UniFFI returns no wiped buffer, so crates/ws-native wraps it.
impl ExportRequest {
    /// Opens the hub's whole answer, `sealed`, and returns the bundle it
    /// carries: the checks of section 10.9 in its order, against the hub
    /// root key, this account, this key pair and the request whose
    /// `Whitespace-Signature` header value was `signature`.
    /// `verification_time` is the device's clock when it started to read
    /// the answer.
    ///
    /// The bundle is authentic once this returns. Its own end line and
    /// record count are the caller's to check (identity module README,
    /// "Bundle format"). The bundle is wiped when it is dropped, and so is
    /// every buffer that held plaintext on the way, also when this fails.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) after a first call. The
    /// header's verification errors as the protocol names them (for
    /// example [`WrongSigner`](ErrorCode::WrongSigner) for a key the hub
    /// root did not certify, [`WrongAccount`](ErrorCode::WrongAccount),
    /// [`NotYetValid`](ErrorCode::NotYetValid)), and a header of another
    /// hub as [`Unexpected`](ErrorCode::Unexpected), which the protocol
    /// error has no code of this crate for.
    /// [`WrongSigner`](ErrorCode::WrongSigner) also for a header that
    /// answers another request or names another key.
    /// [`BadSignature`](ErrorCode::BadSignature) for a chunk that does not
    /// open, and [`Malformed`](ErrorCode::Malformed) for a signature value
    /// that does not parse, broken framing, a stream that ends before its
    /// last chunk and bytes after it.
    pub fn open(
        &self,
        signature: &str,
        sealed: &[u8],
        verification_time: u64,
    ) -> Result<Zeroizing<Vec<u8>>> {
        let key = self
            .key
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .ok_or(ErrorCode::InvalidInput)?;
        let signature = RequestSignature::from_header(signature)?;
        let keyring = HubKeyring::new(&self.hub_root_key)?;
        let expected = ExpectedExport {
            account: self.account,
            request: request_id(&signature),
            recipient: key.encapsulation_key(),
        };
        open_sealed_export(
            sealed,
            &key,
            keyring,
            expected,
            UnixTime::from_secs(verification_time),
        )
        .map_err(|error| match error {
            ExportOpenError::Header(error) => error.into(),
            ExportOpenError::WrongRequest | ExportOpenError::WrongRecipient => {
                ErrorCode::WrongSigner.into()
            }
            ExportOpenError::Tampered => ErrorCode::BadSignature.into(),
            ExportOpenError::Malformed
            | ExportOpenError::Incomplete
            | ExportOpenError::TrailingBytes => ErrorCode::Malformed.into(),
        })
    }
}

impl fmt::Debug for ExportRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExportRequest")
            .field("account", &hex(self.account.as_bytes()))
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use ws_crypto::{EncapsulationKey, SignatureAlgorithm, SigningKey};
    use ws_protocol::directory::{HubKeyCertificate, HubKeyRole, HubKeyState};
    use ws_protocol::identity::{Audience, ExportHeader, ExportSealer};

    use super::*;
    use crate::Session;

    const NOW: u64 = 1_800_000_000;
    const ACCOUNT: [u8; 16] = [7; 16];

    /// A hub: its root key, and a directory key the root certified.
    struct Hub {
        root: SigningKey,
        directory: SigningKey,
        certificate: Vec<u8>,
    }

    fn hub() -> Hub {
        let root = SigningKey::generate(SignatureAlgorithm::MlDsa87).unwrap();
        let directory = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
        let certificate = HubKeyCertificate::new(
            HubKeyRole::Directory,
            directory.verifying_key(),
            UnixTime::from_secs(NOW - 60),
            UnixTime::from_secs(NOW + 86_400),
            HubKeyState::Active,
        )
        .unwrap()
        .sign(&root)
        .unwrap()
        .as_bytes()
        .to_vec();
        Hub {
            root,
            directory,
            certificate,
        }
    }

    impl Hub {
        fn root_key(&self) -> Vec<u8> {
            self.root.verifying_key().as_bytes().to_vec()
        }

        /// What the hub answers to the request whose body is `body` and
        /// whose signature header is `signature`: a sealed export of
        /// `chunks` for `account`.
        fn answer(
            &self,
            account: [u8; 16],
            body: &str,
            signature: &str,
            chunks: &[&[u8]],
        ) -> Vec<u8> {
            let recipient = recipient_of(body);
            let request = request_id(&RequestSignature::from_header(signature).unwrap());
            let (ciphertext, shared) = ExportSealer::encapsulate(&recipient).unwrap();
            let header = ExportHeader::new(
                Audience::of(self.root.verifying_key()),
                AccountId::from_bytes(account),
                request,
                &recipient,
                ciphertext,
                UnixTime::from_secs(NOW),
            )
            .unwrap()
            .sign(&self.directory)
            .unwrap();
            let (mut sealer, mut out) =
                ExportSealer::start(&header, &shared, std::slice::from_ref(&self.certificate))
                    .unwrap();
            for (i, chunk) in chunks.iter().enumerate() {
                out.extend(sealer.seal(chunk, i + 1 == chunks.len()).unwrap());
            }
            out
        }
    }

    fn recipient_of(body: &str) -> EncapsulationKey {
        let value: serde_json::Value = serde_json::from_str(body).unwrap();
        let bytes = URL_SAFE_NO_PAD
            .decode(value["recipient_key"].as_str().unwrap())
            .unwrap();
        EncapsulationKey::from_bytes(&bytes).unwrap()
    }

    /// A request signed by a device of the account, as the app sends it.
    fn signed(hub: &Hub, body: &str) -> String {
        let device = Session::generate(&ACCOUNT, &hub.root_key()).unwrap();
        let path = format!("/identity/accounts/{}/export", hex(&ACCOUNT));
        device
            .sign_request("POST", &path, "", body.as_bytes(), NOW)
            .unwrap()
    }

    fn code<T: fmt::Debug>(result: Result<T>) -> ErrorCode {
        result.unwrap_err().code()
    }

    #[test]
    fn an_export_opens_once_into_its_bundle() {
        let hub = hub();
        let request = ExportRequest::generate(&ACCOUNT, &hub.root_key()).unwrap();
        let body = request.body();
        assert_eq!(recipient_of(&body).algorithm(), EXPORT_KEM_ALGORITHM);
        let signature = signed(&hub, &body);
        let sealed = hub.answer(ACCOUNT, &body, &signature, &[b"first line\n", b"end\n"]);
        assert_eq!(
            request.open(&signature, &sealed, NOW).unwrap().as_slice(),
            b"first line\nend\n"
        );
        // Section 10.9: at most one result per request, then the key goes.
        assert_eq!(
            code(request.open(&signature, &sealed, NOW)),
            ErrorCode::InvalidInput
        );
    }

    #[test]
    fn every_request_has_a_key_pair_of_its_own() {
        let hub = hub();
        let one = ExportRequest::generate(&ACCOUNT, &hub.root_key()).unwrap();
        let two = ExportRequest::generate(&ACCOUNT, &hub.root_key()).unwrap();
        assert_ne!(one.body(), two.body());
    }

    #[test]
    fn an_answer_to_another_request_does_not_open() {
        let hub = hub();
        let request = ExportRequest::generate(&ACCOUNT, &hub.root_key()).unwrap();
        let body = request.body();
        let signature = signed(&hub, &body);
        let other = signed(&hub, &body);
        let sealed = hub.answer(ACCOUNT, &body, &other, &[b"x"]);
        assert_eq!(
            code(request.open(&signature, &sealed, NOW)),
            ErrorCode::WrongSigner
        );
    }

    #[test]
    fn an_answer_for_another_key_pair_does_not_open() {
        let hub = hub();
        let request = ExportRequest::generate(&ACCOUNT, &hub.root_key()).unwrap();
        let other = ExportRequest::generate(&ACCOUNT, &hub.root_key()).unwrap();
        let signature = signed(&hub, &request.body());
        let sealed = hub.answer(ACCOUNT, &other.body(), &signature, &[b"x"]);
        assert_eq!(
            code(request.open(&signature, &sealed, NOW)),
            ErrorCode::WrongSigner
        );
    }

    #[test]
    fn an_answer_for_another_account_does_not_open() {
        let hub = hub();
        let request = ExportRequest::generate(&ACCOUNT, &hub.root_key()).unwrap();
        let body = request.body();
        let signature = signed(&hub, &body);
        let sealed = hub.answer([8; 16], &body, &signature, &[b"x"]);
        assert_eq!(
            code(request.open(&signature, &sealed, NOW)),
            ErrorCode::WrongAccount
        );
    }

    #[test]
    fn an_answer_of_another_hub_does_not_open() {
        let hub = hub();
        let other = self::hub();
        let request = ExportRequest::generate(&ACCOUNT, &hub.root_key()).unwrap();
        let body = request.body();
        let signature = signed(&hub, &body);
        let sealed = other.answer(ACCOUNT, &body, &signature, &[b"x"]);
        // The other hub's directory key has no certificate from this hub's
        // root, so the header has no usable signer.
        assert_eq!(
            code(request.open(&signature, &sealed, NOW)),
            ErrorCode::WrongSigner
        );
    }

    #[test]
    fn a_changed_chunk_does_not_open() {
        let hub = hub();
        let request = ExportRequest::generate(&ACCOUNT, &hub.root_key()).unwrap();
        let body = request.body();
        let signature = signed(&hub, &body);
        let mut sealed = hub.answer(ACCOUNT, &body, &signature, &[b"some records"]);
        if let Some(last) = sealed.last_mut() {
            *last ^= 1;
        }
        assert_eq!(
            code(request.open(&signature, &sealed, NOW)),
            ErrorCode::BadSignature
        );
    }

    #[test]
    fn a_cut_or_extended_answer_does_not_open() {
        let hub = hub();
        for change in [
            |sealed: &mut Vec<u8>| sealed.truncate(sealed.len() - 1),
            |sealed: &mut Vec<u8>| sealed.push(0),
        ] {
            let request = ExportRequest::generate(&ACCOUNT, &hub.root_key()).unwrap();
            let body = request.body();
            let signature = signed(&hub, &body);
            let mut sealed = hub.answer(ACCOUNT, &body, &signature, &[b"one", b"two"]);
            change(&mut sealed);
            assert_eq!(
                code(request.open(&signature, &sealed, NOW)),
                ErrorCode::Malformed
            );
        }
    }

    #[test]
    fn a_header_from_the_future_does_not_open() {
        let hub = hub();
        let request = ExportRequest::generate(&ACCOUNT, &hub.root_key()).unwrap();
        let body = request.body();
        let signature = signed(&hub, &body);
        let sealed = hub.answer(ACCOUNT, &body, &signature, &[b"x"]);
        assert_eq!(
            code(request.open(&signature, &sealed, NOW - 301)),
            ErrorCode::NotYetValid
        );
    }

    #[test]
    fn a_request_needs_an_account_and_a_hub_root_key() {
        let hub = hub();
        assert_eq!(
            code(ExportRequest::generate(&[0; 15], &hub.root_key())),
            ErrorCode::InvalidInput
        );
        let device_key = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
        assert_eq!(
            code(ExportRequest::generate(
                &ACCOUNT,
                device_key.verifying_key().as_bytes()
            )),
            ErrorCode::UnsupportedAlgorithm
        );
    }

    #[test]
    fn debug_output_names_only_the_account() {
        let hub = hub();
        let request = ExportRequest::generate(&ACCOUNT, &hub.root_key()).unwrap();
        assert_eq!(
            format!("{request:?}"),
            format!("ExportRequest {{ account: {:?}, .. }}", hex(&ACCOUNT))
        );
    }
}
