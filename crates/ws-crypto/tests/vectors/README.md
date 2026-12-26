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

## Where the tests run

CI runs the whole `ws-crypto` test suite, vectors and property tests, in these builds. Each libcrux path is a separate build, chosen by the environment variables that the libcrux build scripts read.

| Target | Runner | libcrux path | Job and step |
|---|---|---|---|
| `x86_64-unknown-linux-gnu` | `ubuntu-latest` | AVX2, chosen at run time | `rust`, `cargo nextest run --workspace` |
| `x86_64-unknown-linux-gnu` | `ubuntu-latest` | portable, `LIBCRUX_DISABLE_SIMD256=1` | `rust`, portable step |
| `aarch64-unknown-linux-gnu` | `ubuntu-24.04-arm`, native | NEON | `crypto-aarch64` |
| `aarch64-unknown-linux-gnu` | `ubuntu-24.04-arm`, native | portable, `LIBCRUX_DISABLE_SIMD128=1` | `crypto-aarch64` |
| `wasm32-wasip1` | `ubuntu-latest`, in wasmtime | portable, the only one on wasm | `crypto-targets` |

The known answers alone, without the property tests, also run for the targets of the phone apps, in the workflows that build those apps:

| Target | Runner | libcrux path | Workflow |
|---|---|---|---|
| `aarch64-linux-android` | `ubuntu-latest`, in `qemu-aarch64` | NEON | `android.yml` |
| `aarch64-apple-ios-sim` | `macos-26`, in the simulator | NEON | `ios.yml`, on `main` only |

A wrong answer in the iOS simulator therefore shows after the merge. Rejected: running it on pull requests too, since macOS runners are short. Neither workflow starts for a change of the tests or vectors alone; the builds above run those, and the phone targets take them with the next change that starts a build.

The vector files are compiled into the test binaries with `include_str!`, so the tests need no file system on any target.

To run the aarch64 and wasm tests on an x86_64 machine, use an emulator or a wasm runtime as the test runner:

```sh
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER="qemu-aarch64 -L /usr/aarch64-linux-gnu" \
  cargo test -p ws-crypto --target aarch64-unknown-linux-gnu

CARGO_TARGET_WASM32_WASIP1_RUNNER=wasmtime \
  cargo test -p ws-crypto --target wasm32-wasip1
```

### What the phone runs show

The tests are compiled for the target of the app and linked with its C library: Android's, statically, and that of the iOS simulator. They show that the compiler gives right answers for these targets. They do not show how the CPU of a phone runs the code, and the iOS app is built for `aarch64-apple-ios`, the simulator's sibling. Rejected: an Android emulator, which takes minutes to start and tests the same instructions.

### What the wasm run shows

The web app builds `wasm32-unknown-unknown`. Tests there need a JavaScript host and a harness such as `wasm-bindgen-test`. We test `wasm32-wasip1` instead, which runs under wasmtime with the standard test harness and no change to the tests.

The run shows that the portable libcrux code, BLAKE3 and XChaCha20-Poly1305 give the right answers when compiled to wasm32. Both wasm targets compile that code the same way. It does not show:

- that randomness works on `wasm32-unknown-unknown`. There it comes from Web Crypto through `getrandom`'s `wasm_js` backend. On `wasm32-wasip1` it comes from the WASI `random_get` call.
- how a browser or Node.js engine runs the code. Wasmtime is a different engine.

### Tests that do not run everywhere

- `context_longer_than_255_bytes_panics` in `tests/api.rs` is ignored on `wasm32-wasip1`. That target aborts on panic, so the test harness cannot catch the expected panic. It runs on every build that unwinds on panic.
- On `wasm32-wasip1` a property case that panics aborts the test binary, without shrinking the input. Rerun it on x86_64 to get a minimal case. A case that fails through `prop_assert!` returns an error and shrinks as usual.
