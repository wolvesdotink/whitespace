//! The sealed account export of section 10.9 of the identity protocol:
//! what a network observer sees, and what a change of the bytes or a
//! substituted export does to the device that opens it.

use ws_crypto::{DecapsulationKey, KemAlgorithm, SignatureAlgorithm, SigningKey};
use ws_protocol::directory::{HubKeyCertificate, HubKeyRole, HubKeyState, HubKeyring};
use ws_protocol::identity::{
    Audience, ExpectedExport, ExportHeader, ExportOpenError, ExportSealer, HttpRequest,
    MAX_EXPORT_CHUNK_LEN, RequestSignature, open_sealed_export, request_id,
};
use ws_protocol::{AccountId, Error, UnixTime};

const NOW: u64 = 1_800_000_000;

fn now() -> UnixTime {
    UnixTime::from_secs(NOW)
}

fn key(algorithm: SignatureAlgorithm) -> SigningKey {
    SigningKey::generate(algorithm).unwrap_or_else(|err| panic!("{err}"))
}

/// A hub: its root key, a directory key and that key's certificate.
struct Hub {
    root: SigningKey,
    directory: SigningKey,
    certificate: Vec<u8>,
}

impl Hub {
    fn new() -> Self {
        let root = key(SignatureAlgorithm::MlDsa87);
        let directory = key(SignatureAlgorithm::MlDsa65);
        let certificate = certify(
            &root,
            &directory,
            HubKeyRole::Directory,
            HubKeyState::Active,
        );
        Self {
            root,
            directory,
            certificate,
        }
    }

    fn audience(&self) -> Audience {
        Audience::of(self.root.verifying_key())
    }

    /// The device's keyring: only the hub root key, as the app ships it.
    fn keyring(&self) -> HubKeyring {
        HubKeyring::new(self.root.verifying_key()).unwrap_or_else(|err| panic!("{err}"))
    }
}

fn certify(root: &SigningKey, key: &SigningKey, role: HubKeyRole, state: HubKeyState) -> Vec<u8> {
    HubKeyCertificate::new(
        role,
        key.verifying_key(),
        UnixTime::from_secs(NOW - 1000),
        UnixTime::from_secs(NOW + 86_400),
        state,
    )
    .and_then(|c| c.sign(root))
    .unwrap_or_else(|err| panic!("{err}"))
    .as_bytes()
    .to_vec()
}

/// A device's export request: the recipient key pair and the signature.
struct Request {
    account: AccountId,
    recipient: DecapsulationKey,
    signature: RequestSignature,
}

impl Request {
    fn new(hub: &Hub) -> Self {
        let account = AccountId::from_bytes([7; 16]);
        let device = key(SignatureAlgorithm::MlDsa65);
        let recipient = DecapsulationKey::generate(KemAlgorithm::MlKem1024)
            .unwrap_or_else(|err| panic!("{err}"));
        let body = recipient.encapsulation_key().as_bytes().to_vec();
        let http = HttpRequest::new("POST", "/identity/accounts/x/export", "", &body);
        let signature = RequestSignature::sign(&device, account, &hub.audience(), &http, now())
            .unwrap_or_else(|err| panic!("{err}"));
        Self {
            account,
            recipient,
            signature,
        }
    }

    fn expected(&self) -> ExpectedExport<'_> {
        ExpectedExport {
            account: self.account,
            request: request_id(&self.signature),
            recipient: self.recipient.encapsulation_key(),
        }
    }
}

/// The hub's answer to `request`, with `plaintext` in chunks of at most
/// `chunk` bytes, signed by `signer` and carrying `certificates`. Returns
/// the bytes and the offsets at which each chunk frame starts.
fn seal(
    hub: &Hub,
    signer: &SigningKey,
    certificates: &[Vec<u8>],
    request: &Request,
    plaintext: &[u8],
    chunk: usize,
) -> (Vec<u8>, Vec<usize>) {
    let recipient = request.recipient.encapsulation_key();
    let (ciphertext, shared) =
        ExportSealer::encapsulate(recipient).unwrap_or_else(|err| panic!("{err}"));
    let header = ExportHeader::new(
        hub.audience(),
        request.account,
        request_id(&request.signature),
        recipient,
        ciphertext,
        now(),
    )
    .and_then(|h| h.sign(signer))
    .unwrap_or_else(|err| panic!("{err}"));
    let (mut sealer, mut bytes) =
        ExportSealer::start(&header, &shared, certificates).unwrap_or_else(|err| panic!("{err}"));
    let mut offsets = Vec::new();
    let chunks: Vec<&[u8]> = if plaintext.is_empty() {
        vec![&[]]
    } else {
        plaintext.chunks(chunk).collect()
    };
    for (i, piece) in chunks.iter().enumerate() {
        offsets.push(bytes.len());
        let frame = sealer
            .seal(piece, i + 1 == chunks.len())
            .unwrap_or_else(|err| panic!("{err}"));
        bytes.extend_from_slice(&frame);
    }
    (bytes, offsets)
}

fn bundle() -> Vec<u8> {
    let mut text = String::from("{\"type\":\"header\",\"secret_handle\":\"quiet.fern\"}\n");
    for i in 0..2000 {
        text.push_str(&format!(
            "{{\"type\":\"record\",\"n\":{i},\"bio\":\"private words\"}}\n"
        ));
    }
    text.push_str("{\"type\":\"end\",\"records\":2000}\n");
    text.into_bytes()
}

fn open(hub: &Hub, request: &Request, bytes: &[u8]) -> Result<Vec<u8>, ExportOpenError> {
    open_sealed_export(
        bytes,
        &request.recipient,
        hub.keyring(),
        request.expected(),
        now(),
    )
    .map(|plaintext| plaintext.to_vec())
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn the_device_opens_its_export_and_an_observer_reads_nothing() {
    let hub = Hub::new();
    let request = Request::new(&hub);
    let plaintext = bundle();
    let (bytes, offsets) = seal(
        &hub,
        &hub.directory,
        std::slice::from_ref(&hub.certificate),
        &request,
        &plaintext,
        4096,
    );
    assert!(offsets.len() > 10, "several chunks");
    assert_eq!(open(&hub, &request, &bytes), Ok(plaintext.clone()));

    // Nothing of the bundle appears in the bytes on the wire, and the
    // observer, who saw the request with its encapsulation key and the
    // whole answer, holds no key that opens it.
    for needle in [
        &b"quiet.fern"[..],
        b"private words",
        b"records",
        b"{\"type\"",
    ] {
        assert!(!contains(&bytes, needle));
    }
    let observer =
        DecapsulationKey::generate(KemAlgorithm::MlKem1024).unwrap_or_else(|err| panic!("{err}"));
    let eavesdropped =
        open_sealed_export(&bytes, &observer, hub.keyring(), request.expected(), now());
    assert_eq!(eavesdropped.err(), Some(ExportOpenError::WrongRecipient));
}

#[test]
fn a_large_export_opens_in_pieces_of_any_size() {
    let hub = Hub::new();
    let request = Request::new(&hub);
    let plaintext: Vec<u8> = (0..(3 * MAX_EXPORT_CHUNK_LEN + 17))
        .map(|i| u8::try_from(i % 251).unwrap_or(0))
        .collect();
    let (bytes, _) = seal(
        &hub,
        &hub.directory,
        std::slice::from_ref(&hub.certificate),
        &request,
        &plaintext,
        MAX_EXPORT_CHUNK_LEN,
    );
    for piece in [1, 7, 4096, bytes.len()] {
        let mut opener = ws_protocol::identity::ExportOpener::new(
            &request.recipient,
            hub.keyring(),
            request.expected(),
            now(),
        );
        let mut opened = Vec::new();
        for part in bytes.chunks(piece) {
            opened.extend_from_slice(&opener.push(part).unwrap_or_else(|err| panic!("{err}")));
        }
        assert_eq!(opener.finish(), Ok(()));
        assert_eq!(opened, plaintext, "pieces of {piece}");
    }
}

#[test]
fn every_changed_byte_is_refused() {
    let hub = Hub::new();
    let request = Request::new(&hub);
    let plaintext = bundle();
    let (bytes, offsets) = seal(
        &hub,
        &hub.directory,
        std::slice::from_ref(&hub.certificate),
        &request,
        &plaintext,
        8192,
    );
    // A byte of the header envelope, of the certificate, of a chunk
    // header and of sealed chunk bytes. Steps of 997 cover all of them.
    for i in (0..bytes.len()).step_by(997) {
        let mut changed = bytes.clone();
        changed[i] ^= 0x01;
        assert!(open(&hub, &request, &changed).is_err(), "byte {i}");
    }
    // Inside a sealed chunk: authentication fails.
    let mut changed = bytes.clone();
    changed[offsets[2] + 40] ^= 0x80;
    assert_eq!(
        open(&hub, &request, &changed),
        Err(ExportOpenError::Tampered)
    );
}

#[test]
fn truncation_reordering_and_extension_are_refused() {
    let hub = Hub::new();
    let request = Request::new(&hub);
    let plaintext = bundle();
    let (bytes, offsets) = seal(
        &hub,
        &hub.directory,
        std::slice::from_ref(&hub.certificate),
        &request,
        &plaintext,
        8192,
    );
    let last = *offsets.last().unwrap_or(&0);

    // The stream stops before the last chunk, as when the hub's export
    // failed or ran past its deadline, or in the middle of a frame.
    assert_eq!(
        open(&hub, &request, &bytes[..last]),
        Err(ExportOpenError::Incomplete)
    );
    assert_eq!(
        open(&hub, &request, &bytes[..last + 10]),
        Err(ExportOpenError::Incomplete)
    );
    assert_eq!(open(&hub, &request, &[]), Err(ExportOpenError::Incomplete));

    // A chunk left out, two swapped, a non-last chunk marked last.
    let mut dropped = bytes[..offsets[1]].to_vec();
    dropped.extend_from_slice(&bytes[offsets[2]..]);
    assert_eq!(
        open(&hub, &request, &dropped),
        Err(ExportOpenError::Tampered)
    );
    let mut swapped = bytes[..offsets[1]].to_vec();
    swapped.extend_from_slice(&bytes[offsets[2]..offsets[3]]);
    swapped.extend_from_slice(&bytes[offsets[1]..offsets[2]]);
    swapped.extend_from_slice(&bytes[offsets[3]..]);
    assert_eq!(
        open(&hub, &request, &swapped),
        Err(ExportOpenError::Tampered)
    );
    let mut marked = bytes[..offsets[2]].to_vec();
    marked[offsets[1]] = 1;
    assert_eq!(
        open(&hub, &request, &marked),
        Err(ExportOpenError::Tampered)
    );

    // Anything after the last chunk, also a copy of a chunk.
    let mut extended = bytes.clone();
    extended.extend_from_slice(&bytes[offsets[1]..offsets[2]]);
    assert_eq!(
        open(&hub, &request, &extended),
        Err(ExportOpenError::TrailingBytes)
    );
}

#[test]
fn a_substituted_export_is_refused() {
    let hub = Hub::new();
    let request = Request::new(&hub);
    let plaintext = bundle();

    // Someone who saw the encapsulation key seals an export of their own
    // with a directory key the hub root key never certified.
    let forger = key(SignatureAlgorithm::MlDsa65);
    let (forged, _) = seal(&hub, &forger, &[], &request, b"{\"type\":\"end\"}\n", 64);
    assert_eq!(
        open(&hub, &request, &forged),
        Err(ExportOpenError::Header(Error::WrongSigner))
    );
    // A certificate signed by another root key does not help.
    let other_root = key(SignatureAlgorithm::MlDsa87);
    let foreign = certify(
        &other_root,
        &forger,
        HubKeyRole::Directory,
        HubKeyState::Active,
    );
    let (forged, _) = seal(&hub, &forger, &[foreign], &request, b"x", 64);
    assert_eq!(
        open(&hub, &request, &forged),
        Err(ExportOpenError::Header(Error::WrongSigner))
    );
    // Nor does a hub key of another role, such as the media key.
    let media = key(SignatureAlgorithm::MlDsa65);
    let media_certificate = certify(&hub.root, &media, HubKeyRole::Media, HubKeyState::Active);
    let (forged, _) = seal(&hub, &media, &[media_certificate], &request, b"x", 64);
    assert_eq!(
        open(&hub, &request, &forged),
        Err(ExportOpenError::Header(Error::WrongSigner))
    );
    // A retired directory key signs nothing that counts.
    let retired = certify(
        &hub.root,
        &hub.directory,
        HubKeyRole::Directory,
        HubKeyState::Retired(UnixTime::from_secs(NOW - 10)),
    );
    let (sealed, _) = seal(
        &hub,
        &hub.directory,
        &[hub.certificate.clone(), retired],
        &request,
        &plaintext,
        4096,
    );
    assert_eq!(
        open(&hub, &request, &sealed),
        Err(ExportOpenError::Header(Error::WrongSigner))
    );

    // A genuine export of the same hub, for another request of the same
    // account: replayed or swapped in, it answers another request.
    let other = Request::new(&hub);
    let (genuine, _) = seal(
        &hub,
        &hub.directory,
        std::slice::from_ref(&hub.certificate),
        &other,
        &plaintext,
        4096,
    );
    let opened = open_sealed_export(
        &genuine,
        &request.recipient,
        hub.keyring(),
        ExpectedExport {
            recipient: other.recipient.encapsulation_key(),
            ..request.expected()
        },
        now(),
    );
    assert_eq!(opened, Err(ExportOpenError::WrongRequest));
    assert_eq!(
        open(&hub, &request, &genuine),
        Err(ExportOpenError::WrongRequest)
    );

    // An export of another hub, whose audience the device did not ask.
    let elsewhere = Hub::new();
    let (foreign_hub, _) = seal(
        &elsewhere,
        &elsewhere.directory,
        std::slice::from_ref(&elsewhere.certificate),
        &request,
        &plaintext,
        4096,
    );
    assert_eq!(
        open(&hub, &request, &foreign_hub),
        Err(ExportOpenError::Header(Error::WrongSigner))
    );
    // An export of this hub for another account.
    let mut for_other_account = Request::new(&hub);
    for_other_account.account = AccountId::from_bytes([8; 16]);
    let (sealed, _) = seal(
        &hub,
        &hub.directory,
        std::slice::from_ref(&hub.certificate),
        &for_other_account,
        &plaintext,
        4096,
    );
    assert_eq!(
        open(&hub, &request, &sealed),
        Err(ExportOpenError::Header(Error::WrongAccount))
    );
}

#[test]
fn the_hub_signs_only_within_the_certified_time_without_skew() {
    use ws_protocol::KeyId;
    use ws_protocol::identity::check_export_signer;
    let hub = Hub::new();
    let mut keyring = hub.keyring();
    keyring
        .add(&hub.certificate, now())
        .unwrap_or_else(|err| panic!("{err}"));
    let id = KeyId::of(hub.directory.verifying_key());
    let at = |secs: u64| check_export_signer(&keyring, &id, UnixTime::from_secs(secs));
    // Issued at NOW - 1000, valid until NOW + 86400.
    assert_eq!(at(NOW - 1000), Ok(()));
    assert_eq!(at(NOW + 86_399), Ok(()));
    assert_eq!(at(NOW - 1001), Err(Error::WrongSigner));
    assert_eq!(at(NOW + 86_400), Err(Error::WrongSigner));
    // A retired key signs nothing.
    let mut retired = hub.keyring();
    retired
        .add(
            &certify(
                &hub.root,
                &hub.directory,
                HubKeyRole::Directory,
                HubKeyState::Retired(now()),
            ),
            now(),
        )
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(
        check_export_signer(&retired, &id, now()),
        Err(Error::WrongSigner)
    );
}
