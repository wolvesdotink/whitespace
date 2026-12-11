//! Published test vectors for BLAKE3 and XChaCha20-Poly1305, run through the
//! public API.

use serde::Deserialize;
use ws_crypto::{ContentHash, ContentHasher, Error, NONCE_LEN, SymmetricKey};

#[derive(Deserialize)]
struct Blake3Vectors {
    cases: Vec<Blake3Case>,
}

#[derive(Deserialize)]
struct Blake3Case {
    input_len: usize,
    hash: String,
}

/// The official BLAKE3 vectors. Each `hash` is an extended output. Its first
/// 32 bytes, 64 hex digits, are the default 256-bit hash.
#[test]
fn blake3_official_vectors() {
    let vectors: Blake3Vectors =
        serde_json::from_str(include_str!("vectors/blake3.json")).expect("vector file parses");
    assert!(vectors.cases.len() >= 30);
    for case in &vectors.cases {
        // The input is the repeating byte sequence 0, 1, ..., 250.
        let input: Vec<u8> = (0..case.input_len).map(|i| (i % 251) as u8).collect();
        let expected = &case.hash[..64];

        let one_shot = ContentHash::of(&input);
        assert_eq!(one_shot.to_hex(), expected, "input_len {}", case.input_len);

        // Streaming in uneven pieces gives the same hash.
        let mut hasher = ContentHasher::new();
        for piece in input.chunks(1000) {
            hasher.update(piece);
        }
        assert_eq!(hasher.finalize(), one_shot, "input_len {}", case.input_len);
    }
}

fn unhex(text: &str) -> Vec<u8> {
    let text: String = text.split_whitespace().collect();
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

/// draft-irtf-cfrg-xchacha-03, appendix A.3.1, opened through the public
/// API. Our sealed format is nonce, then ciphertext, then tag.
#[test]
fn xchacha20_poly1305_ietf_draft_vector() {
    let key: [u8; 32] = unhex("808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f")
        .try_into()
        .unwrap();
    let nonce = unhex("404142434445464748494a4b4c4d4e4f5051525354555657");
    let aad = unhex("50515253c0c1c2c3c4c5c6c7");
    let plaintext = unhex(
        "4c616469657320616e642047656e746c656d656e206f662074686520636c6173
         73206f66202739393a204966204920636f756c64206f6666657220796f75206f
         6e6c79206f6e652074697020666f7220746865206675747572652c2073756e73
         637265656e20776f756c642062652069742e",
    );
    let ciphertext = unhex(
        "bd6d179d3e83d43b9576579493c0e939572a1700252bfaccbed2902c21396cbb
         731c7f1b0b4aa6440bf3a82f4eda7e39ae64c6708c54c216cb96b72e1213b452
         2f8c9ba40db5d945b11b69b982c1bb9e3f3fac2bc369488f76b2383565d3fff9
         21f9664c97637da9768812f615c68b13b52e",
    );
    let tag = unhex("c0875924c1c7987947deafd8780acf49");

    let mut sealed = nonce.clone();
    sealed.extend_from_slice(&ciphertext);
    sealed.extend_from_slice(&tag);
    assert_eq!(nonce.len(), NONCE_LEN);

    let key = SymmetricKey::from_random_bytes(&key);
    assert_eq!(key.open(&sealed, &aad).unwrap(), plaintext);
    assert_eq!(key.open(&sealed, b"other"), Err(Error::Decryption));
}
