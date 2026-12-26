//! What the hub accepts as a key package (messaging section 6.1).

use crate::support;

use openmls::prelude::{
    Capabilities, CredentialType, ExtensionType, KeyPackage, Lifetime, ProposalType,
};
use support::{
    CertifiedClient, ENCRYPTION_KEY_AT, INIT_KEY_AT, serialize_key_package, with_broken_key,
};
use ws_mls::KeyPackageCheckError as Refused;
use ws_mls::{CERTIFICATE_EXTENSION_TYPE, CIPHERSUITE, Error, verify_key_package};
use ws_protocol::{AccountId, UnixTime};

const NOW: u64 = 1_700_000_000;

fn at(secs: u64) -> UnixTime {
    UnixTime::from_secs(secs)
}

/// A key package of `client`, valid from an hour before [`NOW`] until
/// `not_after`.
fn package(client: &CertifiedClient, capabilities: Capabilities, not_after: u64) -> Vec<u8> {
    let bundle = KeyPackage::builder()
        .leaf_node_capabilities(capabilities)
        .leaf_node_extensions(client.identity.leaf_extensions.clone())
        .key_package_lifetime(Lifetime::init(NOW - 3600, not_after))
        .build(
            CIPHERSUITE,
            &client.provider,
            &client.identity.signer,
            client.identity.credential.clone(),
        )
        .expect("key package");
    serialize_key_package(bundle.key_package())
}

/// The capabilities every client advertises, and the given ones on top.
fn more(extensions: &[ExtensionType], proposals: &[ProposalType]) -> Capabilities {
    let extensions = [&[CERTIFICATE_EXTENSION_TYPE], extensions].concat();
    Capabilities::new(
        None,
        Some(&[CIPHERSUITE]),
        Some(&extensions),
        Some(proposals),
        Some(&[CredentialType::Basic]),
    )
}

/// Each package against the checks of section 6.1, published by Bob's phone.
#[test]
fn the_hub_accepts_only_sound_key_packages_of_the_publishing_device() {
    let bob = AccountId::from_bytes([2; 16]);
    let phone = CertifiedClient::new(bob);
    let laptop = CertifiedClient::new(bob);
    // Bob's phone certifies a key under Eve's account.
    let mut eve = CertifiedClient::new(AccountId::from_bytes([9; 16]));
    eve.identity = ws_mls::new_mls_identity(&phone.device_key, eve.account, at(NOW)).expect("id");

    let end = NOW + 100;
    let usual = ws_mls::capabilities;
    let good = package(&phone, usual(), end);
    let eves = package(&eve, usual(), end);
    let laptops = package(&laptop, usual(), end);
    // The suite follows the two bytes of the MLS version: P-521 here.
    let mut suite = good.clone();
    suite[2..4].copy_from_slice(&[0, 5]);
    let extension = more(&[ExtensionType::ExternalSenders], &[]);
    let extension = package(&phone, extension, end);
    let proposal = package(&phone, more(&[], &[ProposalType::ExternalInit]), end);
    let mut forged = good.clone();
    *forged.last_mut().expect("bytes") ^= 1;
    let init_key = with_broken_key(&good, INIT_KEY_AT, &phone.identity.signer);
    let leaf_key = with_broken_key(&good, ENCRYPTION_KEY_AT, &phone.identity.signer);
    let leaf_refused = Refused::Leaf(Error::BadEncryptionKey(0));
    let over = package(&phone, usual(), NOW);
    let longer = [&good[..], &[0]].concat();
    let signer = Error::CertificateInvalid(0, ws_protocol::Error::WrongSigner);
    let signer = Err(Refused::Leaf(signer));
    let cases = [
        ("sound", good, Ok(at(end))),
        ("another account", eves, signer.clone()),
        ("another device", laptops, signer),
        ("wrong suite", suite, Err(Refused::WrongSuite)),
        ("extension", extension, Err(Refused::WrongCapabilities)),
        ("proposal", proposal, Err(Refused::WrongCapabilities)),
        ("signature", forged, Err(Refused::BadSignature)),
        ("init key", init_key, Err(Refused::Malformed)),
        ("encryption key", leaf_key, Err(leaf_refused)),
        ("lifetime", over, Err(Refused::Lifetime)),
        ("one byte more", longer, Err(Refused::Malformed)),
    ];
    let device = phone.device_key_answer();
    for (name, bytes, expected) in cases {
        let found = verify_key_package(&phone.provider, &bytes, &device, at(NOW));
        assert_eq!(found, expected, "{name}");
    }
}
