//! Which leaves a verifier accepts (messaging section 5.3).

use crate::support;

use openmls::prelude::*;
use support::{CertifiedClient, NOW, account, lookup_for};
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_mls::{CIPHERSUITE, DeviceSigner, Error, verify_all_leaves, verify_leaf};
use ws_protocol::UnixTime;
use ws_protocol::post::KeyStatus::{Active, RevokedAt};

/// A key package whose leaf signs with `signer` and carries `credential`
/// and `extensions`.
fn leaf_package(
    signer: &DeviceSigner,
    credential: Credential,
    extensions: &Extensions<LeafNode>,
) -> KeyPackage {
    let provider = ws_mls::provider().expect("provider");
    let capabilities = Capabilities::new(
        None,
        Some(&[CIPHERSUITE]),
        Some(&[ws_mls::CERTIFICATE_EXTENSION_TYPE]),
        None,
        Some(&[CredentialType::Basic, CredentialType::X509]),
    );
    let credential = CredentialWithKey {
        credential,
        signature_key: signer.public_key(),
    };
    KeyPackage::builder()
        .leaf_node_capabilities(capabilities)
        .leaf_node_extensions(extensions.clone())
        .build(CIPHERSUITE, &provider, signer, credential)
        .expect("key package")
        .key_package()
        .clone()
}

/// Each leaf with the directory's true answer for the device key that signed
/// its certificate.
#[test]
fn a_leaf_needs_the_certificate_of_a_device_of_its_account() {
    let device = || SigningKey::generate(SignatureAlgorithm::MlDsa65).expect("random source");
    let (bob, eve) = (account(2), account(99));
    let (phone, eves) = (device(), device());
    let identity = |device: &SigningKey, account| {
        ws_mls::new_mls_identity(device, account, NOW).expect("identity")
    };
    let sound = identity(&phone, bob);
    let other = identity(&phone, bob);
    // Eve's device certifies a key under Bob's account, and Bob's device
    // one under Eve's.
    let forged = identity(&eves, bob);
    let misnamed = identity(&phone, eve);

    let basic = |identity: &[u8]| Credential::from(BasicCredential::new(identity.to_vec()));
    let name = basic(bob.as_bytes());
    let x509 = Credential::new(CredentialType::X509, bob.as_bytes().to_vec());
    let leaf = |id: &ws_mls::MlsIdentity, credential: &Credential| {
        leaf_package(&id.signer, credential.clone(), &id.leaf_extensions)
    };
    let good = leaf(&sound, &name);
    let bare = leaf_package(&sound.signer, name.clone(), &Extensions::empty());
    let swapped = leaf_package(&other.signer, name.clone(), &sound.leaf_extensions);
    let revoked = RevokedAt(UnixTime::from_secs(1_699_999_000));
    let invalid = |error| Err(Error::CertificateInvalid(7, error));
    let wrong_signer = invalid(ws_protocol::Error::WrongSigner);
    let wrong_account = invalid(ws_protocol::Error::WrongAccount);
    let (short, x509) = (leaf(&sound, &basic(&[0; 15])), leaf(&sound, &x509));
    let (forged, misnamed) = (leaf(&forged, &name), leaf(&misnamed, &name));

    // The leaf, then the directory's answer: key, account, standing.
    let cases = [
        ("sound", &good, &phone, bob, Active, Ok(())),
        ("revoked", &good, &phone, bob, revoked, wrong_signer.clone()),
        ("forged", &forged, &eves, eve, Active, wrong_signer),
        ("misnamed", &misnamed, &phone, bob, Active, wrong_account),
        (
            "not basic",
            &x509,
            &phone,
            bob,
            Active,
            Err(Error::NotBasicCredential(7)),
        ),
        (
            "15 bytes",
            &short,
            &phone,
            bob,
            Active,
            Err(Error::BadIdentityLength(7)),
        ),
        (
            "bare",
            &bare,
            &phone,
            bob,
            Active,
            Err(Error::MissingCertificateExtension(7)),
        ),
        (
            "another key",
            &swapped,
            &phone,
            bob,
            Active,
            Err(Error::CertificateKeyMismatch(7)),
        ),
    ];
    for (what, package, key, account, status, expected) in cases {
        let directory = |_: &ws_protocol::KeyId| {
            Some(ws_mls::DeviceKeyAnswer {
                key: key.verifying_key(),
                account,
                status,
            })
        };
        let found = verify_leaf(package.leaf_node(), 7, &directory, NOW);
        assert_eq!(found, expected, "{what}");
    }

    // One bad leaf in a tree is found, whatever its place.
    let mut alice = CertifiedClient::new(account(1));
    alice.create_group();
    alice.add(&[bare]);
    let found = verify_all_leaves(alice.group(), &lookup_for(&[&alice]), NOW);
    assert_eq!(found, Err(Error::MissingCertificateExtension(1)));
}
