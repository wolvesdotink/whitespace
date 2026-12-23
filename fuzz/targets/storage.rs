//! Manifests and upload grants: a payload after its structure code. The
//! parser runs behind the signature, so each input is signed first.

#![no_main]

use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_fuzz::unsigned_envelope;
use ws_protocol::{KeyId, ProviderId, SignedGrant, SignedManifest, StructureType, UnixTime};

static KEY: LazyLock<SigningKey> =
    LazyLock::new(|| SigningKey::generate(SignatureAlgorithm::MlDsa65).expect("random source"));
/// After every time in the vectors.
const NOW: UnixTime = UnixTime::from_secs(1 << 40);

fuzz_target!(|data: &[u8]| {
    let Some((&code, payload)) = data.split_first() else {
        return;
    };
    let _ = SignedManifest::from_bytes(data);
    let structure = [StructureType::MediaManifest, StructureType::UploadGrant];
    let structure = structure[usize::from(code != StructureType::MediaManifest.code())];
    let (key, signer) = (KEY.verifying_key(), KeyId::of(KEY.verifying_key()));
    let mut envelope = unsigned_envelope(structure.code(), signer.as_bytes(), payload);
    let signature = KEY.sign(&structure.context(), &envelope).expect("sign");
    let signed_len = envelope.len();
    envelope.extend_from_slice(signature.as_bytes());
    if structure == StructureType::UploadGrant {
        if let Ok(signed) = SignedGrant::from_bytes(&envelope) {
            let _ = signed.verify(key, &ProviderId::of(key), NOW);
        }
    } else if let Ok(signed) = SignedManifest::from_bytes(&envelope)
        && let Ok(manifest) = signed.verify(key, NOW)
    {
        // Each value has one encoding.
        let again = manifest.contents().sign(&KEY).expect("sign");
        assert!(again.as_bytes()[..signed_len] == envelope[..signed_len]);
    }
});
