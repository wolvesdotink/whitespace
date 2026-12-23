# 0001: Library for ML-KEM and ML-DSA

Status: accepted, 2026-12-11. Applies to `crates/ws-crypto`.

## Decision

We use libcrux (`libcrux-ml-kem` and `libcrux-ml-dsa`, both 0.0.13) for ML-KEM and ML-DSA. It is the only candidate that met every hard criterion without changes. It is also pre-release and unaudited, and its ML-DSA code does not wipe secrets. `ws-crypto` hides it behind its own types, so a swap touches one crate.

XChaCha20-Poly1305 comes from RustCrypto `chacha20poly1305` 0.11.0 and BLAKE3 from `blake3` 1.8.9 with its `pure` feature. Neither was part of this comparison.

## Criteria

1. Builds on a machine without cmake or clang.
2. `cargo check --target` passes for `wasm32-unknown-unknown`, `aarch64-linux-android` and `aarch64-apple-ios` with no C cross-compiler.
3. Implements final FIPS 203 and FIPS 204 and passes the NIST ACVP vectors.
4. Key generation from a seed, ML-DSA signing with a context string, hedged signing, ML-KEM-768 and -1024, ML-DSA-65 and -87.
5. Assurance: audits, formal verification, constant-time claims, release maturity, maintenance.
6. Licence compatible with AGPL-3.0 and already allowed in `deny.toml`.

## Comparison

| | libcrux 0.0.13 | RustCrypto `ml-kem` 0.3.7, `ml-dsa` 0.1.3 | `aws-lc-rs` 1.19.0 |
|---|---|---|---|
| 1. Native build, no cmake or clang | yes (M) | yes (M) | yes, `aws-lc-sys` builds with gcc (M) |
| 2. wasm32 / Android / iOS check | 3 of 3 (M) | 3 of 3 with default features off. The default `getrandom` feature fails on wasm32 (M) | 0 of 3. The build script needs `clang`, `aarch64-linux-android-clang` or `xcrun` (M) |
| 3. FIPS 203/204 final, ACVP | yes. Passes our vendored ACVP subset on x86_64, with AVX2 and with the portable path forced (M) | FIPS 203/204 per README, ACVP not run here (R) | FIPS 203/204 per docs, ACVP not run here (R) |
| 4. API | all items (M, from source) | all items (M, from source) | no ML-DSA context parameter, no ML-KEM seed constructor (M, from source) |
| 5. Assurance | hax/F* proofs for portable and AVX2 arithmetic, NTT and serialization. NEON not covered. No audit. Constant time is "best effort". No wiping in ML-DSA. Pre-0.1, releases every few weeks (R) | README: "never been independently audited". Stable 0.x releases (R) | Wraps AWS-LC, a C library with FIPS-validated builds. Stable 1.x (R) |
| 6. Licence | Apache-2.0 | Apache-2.0 OR MIT | ISC AND (Apache-2.0 OR ISC) |

M: measured in this repository on 2026-12-11. R: read in upstream docs, source or advisories, not checked here.

## What we measured

- Spike crates depending on each candidate, built natively and checked for the three targets with the pinned toolchain 1.100.1.
- The libcrux and RustCrypto public APIs in the crate sources of the versions above. For aws-lc-rs: `PqdsaKeyPair::sign(msg, sig)` takes no context, and `kem::DecapsulationKey::new` takes the expanded key.
- `ws-crypto` passes the ACVP keyGen, encapDecap, sigGen and sigVer subsets for every parameter set it exposes, including invalid ciphertexts and failing signatures. We ran them once with libcrux's runtime choice of AVX2 and once with `LIBCRUX_DISABLE_SIMD256=1`.
- Which code path a build uses. Our `Cargo.toml` turns on no `simd128` or `simd256` Cargo feature, but that does not mean the portable path. The build scripts of `libcrux-ml-kem` and `libcrux-ml-dsa` set the `simd256` cfg by default on x86_64 builds and the `simd128` cfg by default on aarch64 builds, so the SIMD code is compiled in for those architectures unless a build turns it off. Which path runs then depends on the CPU: the x86_64 code checks for AVX2 at run time and falls back to the portable code without it. On aarch64 the NEON code is compiled in, and we have not checked here how libcrux selects it at run time. Architectures other than those two, wasm included, get the portable code only. The `LIBCRUX_DISABLE_SIMD256` and `LIBCRUX_DISABLE_SIMD128` environment variables, read by those build scripts, force the portable path.
- `grep` finds no zeroize call in `libcrux-ml-dsa` 0.0.13. `ws-crypto` wipes the expanded signing key it holds, but not the intermediate values inside libcrux.

## What we read

- Advisories against libcrux this year. GHSA-2cgv-28vr-rv6j: wrong results on some aarch64 CPUs from `libcrux-intrinsics`, fixed. GHSA-fhvh-vw7h-9xf3: the AVX2 ML-DSA verifier mishandled a hint edge case, fixed. RUSTSEC-2026-0126: an informational AVX2 reduction issue. The paper "Verification Theatre" (eprint 2026/192) reports bugs that the proofs did not catch, two of them in ML-DSA.
- Against RustCrypto `ml-dsa`: RUSTSEC-2025-0144, a timing side channel in signing, and CVE-2026-24850, accepted repeated hint indices. Both are fixed in current releases.
- `cargo deny check` reports no open advisory for any version we use.

## Why libcrux

aws-lc-rs fails criteria 2 and 4. RustCrypto passes everything except the audit part of criterion 5, which libcrux also misses. Between the two, libcrux carries machine-checked proofs for most of its arithmetic, ships SIMD code for both server and phone CPUs, and releases often: 0.0.11, 0.0.12 and 0.0.13 came out between October and December. RustCrypto has a shorter list of advisories this year and a stable version number. This was a close call. RustCrypto is the fallback.

## Gaps we accept

- No independent audit. Pre-0.1 version numbers. Any release may change the API.
- ML-DSA does not wipe secret intermediate values.
- The proofs do not cover the NEON code that phones run. CI makes up for part of that with tests. The `ws-crypto` tests, with the ACVP, BLAKE3 and XChaCha20-Poly1305 vectors and the property tests, run on native aarch64 Linux with NEON and with the portable path, on x86_64 with AVX2 and with the portable path, and on `wasm32-wasip1` in wasmtime. `libcrux-platform` 0.0.5 reports NEON on every aarch64 CPU, so a default aarch64 build runs the NEON code. Setting `LIBCRUX_DISABLE_SIMD128=1` at build time compiles it out. `crates/ws-crypto/tests/vectors/README.md` lists what runs where.
- No test runs on a phone. The known answers run on the Android target in QEMU, and in the iOS simulator once a change is on `main`; the property tests run on aarch64 Linux only, with the same aarch64 code. The web build is `wasm32-unknown-unknown`, which runs the same portable code as `wasm32-wasip1` but takes randomness from Web Crypto. No test runs in a browser or Node.js.
- Constant-time behaviour is not verified on compiled code.

## Revisit when

- An advisory hits libcrux ML-KEM or ML-DSA that a patch release does not fix, or a fix comes without an advisory.
- The ACVP vectors fail on any target in CI, or on an iOS, Android or wasm build.
- The web app adds a browser test setup. The `ws-crypto` tests should then run on `wasm32-unknown-unknown` as well.
- RustCrypto `ml-kem` and `ml-dsa` get an independent audit.
- aws-lc-rs adds an ML-DSA context parameter and ML-KEM seed keys, and our CI can cross-compile C.
- libcrux reaches 0.1 or changes the API we use.
