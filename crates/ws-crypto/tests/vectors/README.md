# Test vectors

The files here are copies of published test vectors, trimmed to what `ws-crypto` uses. Together they take about 940 KB.

## NIST ACVP vectors for ML-KEM and ML-DSA

Source: https://github.com/usnistgov/ACVP-Server at commit `c719d09ba78c58c8a2083f0967c23fafb2e088bc` (release v1.1.0.44, 2026-12-01). Each file in `acvp/` comes from `gen-val/json-files/<name>/internalProjection.json`, which holds the inputs and the expected outputs in one file.

NIST publishes these vectors as a work of the US government. They are in the public domain in the United States.

`acvp/trim.py` cut the subset. It keeps the JSON structure of the source and drops groups, tests and fields we do not use. To rebuild the files, check out the commit above and run:

```sh
python3 -I trim.py <ACVP-Server checkout> .
```

What the script keeps:

| File | Groups | Tests | Size |
|---|---|---|---|
| `ML-KEM-keyGen-FIPS203.json` | ML-KEM-768 and ML-KEM-1024 | first 3 of each | 52 KB |
| `ML-KEM-encapDecap-FIPS203.json` | encapsulation, 768 and 1024 | first 5 of each | 283 KB |
| | decapsulation, 768 and 1024 | all 10 of each, 5 of them with modified ciphertexts | |
| | encapsulationKeyCheck, 768 and 1024 | all 10 of each, valid and invalid keys | |
| `ML-DSA-keyGen-FIPS204.json` | ML-DSA-65 and ML-DSA-87 | first 3 of each | 82 KB |
| `ML-DSA-sigGen-FIPS204.json` | pure, external interface, deterministic and hedged, 65 and 87 | the 3 with the shortest messages in each group | 277 KB |
| `ML-DSA-sigVer-FIPS204.json` | pure, external interface, 65 and 87 | for each reason, the shortest message: 2 valid cases, 1 each for modified message, z, hint and commitment | 214 KB |

What the script leaves out, and why:

- ML-KEM-512 and ML-DSA-44. We do not expose them.
- decapsulationKeyCheck. It validates an imported expanded decapsulation key. `ws-crypto` only builds decapsulation keys from seeds, so there is nothing to check.
- HashML-DSA (the `preHash` groups), the `internal` signature interface and external mu. `ws-crypto` signs with pure ML-DSA through the external interface only.
- Fields no test reads, such as `sk` in sigVer and `dk` in encapsulation tests.

## BLAKE3

`blake3.json` is `test_vectors/test_vectors.json` from https://github.com/BLAKE3-team/BLAKE3 at commit `3d2992d47ca48a023da9f20dd458d1dadc3ab895`, unchanged. SHA-256 of the file: `dcb91ea8accc77e6d6e632af7cdc1a99a9f3ae78cf648da595c7d064db32f624`. The BLAKE3 authors release it under CC0-1.0, Apache-2.0 or Apache-2.0 with LLVM exception. The tests use the `hash` field. Its first 32 bytes are the default 256-bit output.

## XChaCha20-Poly1305

The one AEAD vector, from section A.3.1 of draft-irtf-cfrg-xchacha-03 (https://datatracker.ietf.org/doc/html/draft-irtf-cfrg-xchacha-03), is short enough to sit inline in `tests/vectors.rs` and `src/aead.rs`.
