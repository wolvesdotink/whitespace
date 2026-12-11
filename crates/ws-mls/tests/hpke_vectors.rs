//! Checks the HPKE that OpenMLS uses for our suite against the published
//! test vector for ML-KEM-1024, HKDF-SHA384 and AES-256-GCM.
//!
//! The vector is section A.3 of draft-ietf-hpke-pq-05, taken from
//! `test-vectors.json` in the draft's repository. `tests/vectors/README.md`
//! says where exactly. The test runs through the same `OpenMlsCrypto`
//! calls that OpenMLS makes, so it covers the code path of the group tests:
//! `DeriveKeyPair` for tree keys, `Decap`, the HKDF-SHA384 key schedule,
//! AES-256-GCM and the exporter.
//!
//! The vector cannot check the sender side. HPKE `Encap` draws fresh
//! randomness and the provider gives no way to fix it. The group tests show
//! that both sides agree.

use openmls_traits::{
    OpenMlsProvider,
    crypto::OpenMlsCrypto,
    types::{HpkeCiphertext, HpkeConfig},
};
use serde::Deserialize;
use ws_mls::CIPHERSUITE;

#[derive(Deserialize)]
struct Vector {
    kem_id: u16,
    kdf_id: u16,
    aead_id: u16,
    info: String,
    #[serde(rename = "ikmR")]
    ikm_r: String,
    #[serde(rename = "skRm")]
    sk_rm: String,
    #[serde(rename = "pkRm")]
    pk_rm: String,
    enc: String,
    encryptions: Vec<Encryption>,
    exports: Vec<Export>,
}

#[derive(Deserialize)]
struct Encryption {
    aad: String,
    ct: String,
    pt: String,
}

#[derive(Deserialize)]
struct Export {
    exporter_context: String,
    #[serde(rename = "L")]
    length: usize,
    exported_value: String,
}

fn hex(text: &str) -> Vec<u8> {
    assert!(text.len().is_multiple_of(2), "odd hex length");
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex digit"))
        .collect()
}

fn vector() -> Vector {
    serde_json::from_str(include_str!(
        "vectors/hpke-mlkem1024-hkdfsha384-aes256gcm.json"
    ))
    .expect("vector file")
}

fn config() -> HpkeConfig {
    HpkeConfig(
        CIPHERSUITE.hpke_kem_algorithm(),
        CIPHERSUITE.hpke_kdf_algorithm(),
        CIPHERSUITE.hpke_aead_algorithm(),
    )
}

#[test]
fn vector_matches_the_suite() {
    let v = vector();
    assert_eq!(v.kem_id, CIPHERSUITE.hpke_kem_algorithm() as u16);
    assert_eq!(v.kdf_id, CIPHERSUITE.hpke_kdf_algorithm() as u16);
    assert_eq!(v.aead_id, CIPHERSUITE.hpke_aead_algorithm() as u16);
    assert_eq!((v.kem_id, v.kdf_id, v.aead_id), (0x0042, 0x0002, 0x0002));
}

#[test]
fn derive_key_pair() {
    let v = vector();
    let provider = ws_mls::provider().expect("provider");
    let pair = provider
        .crypto()
        .derive_hpke_keypair(config(), &hex(&v.ikm_r))
        .expect("derive key pair");
    assert_eq!(pair.public, hex(&v.pk_rm), "public key");
    assert_eq!(pair.private.as_ref(), hex(&v.sk_rm), "private key");
}

#[test]
fn open() {
    let v = vector();
    let provider = ws_mls::provider().expect("provider");
    let encryption = &v.encryptions[0];
    let ciphertext = HpkeCiphertext {
        kem_output: hex(&v.enc).into(),
        ciphertext: hex(&encryption.ct).into(),
    };
    let plaintext = provider
        .crypto()
        .hpke_open(
            config(),
            &ciphertext,
            &hex(&v.sk_rm),
            &hex(&v.info),
            &hex(&encryption.aad),
        )
        .expect("open");
    assert_eq!(plaintext, hex(&encryption.pt));

    // A changed ciphertext does not open.
    let mut tampered = hex(&encryption.ct);
    tampered[0] ^= 1;
    let tampered = HpkeCiphertext {
        kem_output: hex(&v.enc).into(),
        ciphertext: tampered.into(),
    };
    assert!(
        provider
            .crypto()
            .hpke_open(
                config(),
                &tampered,
                &hex(&v.sk_rm),
                &hex(&v.info),
                &hex(&encryption.aad),
            )
            .is_err()
    );
}

#[test]
fn export() {
    let v = vector();
    let provider = ws_mls::provider().expect("provider");
    assert_eq!(v.exports.len(), 5);
    for export in &v.exports {
        let secret = provider
            .crypto()
            .hpke_setup_receiver_and_export(
                config(),
                &hex(&v.enc),
                &hex(&v.sk_rm),
                &hex(&v.info),
                &hex(&export.exporter_context),
                export.length,
            )
            .expect("export");
        assert_eq!(secret.as_ref(), hex(&export.exported_value));
    }
}
