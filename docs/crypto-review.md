# What an outside review of the cryptography covers

For whoever reviews it, to make an offer and to start. Step 6 of [Before Whitespace opens](before-opening.md) asks for the review, and private messages open only after it.

Nothing runs in public yet: no release, no user, no server. Private messages, groups, attachments and organisations are written and closed. All of it is in this repository under its [licence](../README.md#licence), and a test hub starts on one machine without an account or a secret. Findings go the way that [SECURITY.md](../SECURITY.md) describes, never into a public issue.

## What to review, the costliest mistake first

Lines are code in Rust, TypeScript, Swift and Kotlin without comments, blank lines and tests, rounded, counted in December 2026. The first number is the core in `ws-crypto`, `ws-protocol`, `ws-mls`, `ws-ffi` and `ws-native`, about 18,500 lines in all, the second the hub's and the app's code around it, about 23,000. `P` is `crates/ws-protocol/src`, `C` is `packages/crypto/src`, `M` is `crates/modules`.

| Part | What a mistake would cost | Specified in | Code | Lines | Tests |
|---|---|---|---|---|---|
| **0. The wrapper around the algorithms** | Everything below | [decision 0001](decisions/0001-crypto-library.md), the docs of the crate | `crates/ws-crypto` | 900 | `cargo test -p ws-crypto` |
| **1. Device keys, root keys and the directory** | Somebody acts as another person, or reads what is meant for them | [identity](protocol/identity.md#6-keys), sections 6 to 11, [directory](protocol/directory.md) | `P/envelope.rs`, `P/identity`, `P/directory`, `M/identity`, `M/directory`, `bins/ws-rootkey` | 4,400 + 9,200 | `cargo test -p ws-protocol -p ws-identity -p ws-directory` |
| **2. The keys of an organisation,** which its members share | Somebody speaks for an organisation, also after they left it | [identity, section 20](protocol/identity.md#20-an-organisations-account), [decision 0007](decisions/0007-organisation-voice.md#1-the-key) | `P/identity/key_sharing.rs`, `crates/ws-ffi/src/organisation.rs`, `M/identity/src/sharing.rs`, `C/organisationKeys.ts` | 400 + 2,100 | `cargo test -p ws-protocol --test key_sharing_vectors`, `cargo test -p ws-ffi --test organisation`, `pnpm --filter @whitespace/crypto test:hub organisation-keys` |
| **3. Private messages:** MLS with ML-KEM-1024 and ML-DSA-87, and our own rules on top | A stranger reads a conversation, or writes in it as a member | [messaging](protocol/messaging.md), sections 4 to 9, [decision 0002](decisions/0002-mls.md) | `crates/ws-mls`, `crates/ws-ffi/src/messenger.rs`, `P/message.rs`, `M/messaging`, `C/messages.ts` | 4,100 + 5,200 | `cargo test -p ws-mls -p ws-messaging`, `pnpm --filter @whitespace/crypto test:hub messages` |
| **4. The 24 words and the backups** | One paper opens every message of a person, or a backup opens without it | [identity, sections 6.1 to 6.5](protocol/identity.md#61-decision-the-recovery-phrase-is-the-root-keys-seed-in-bip-39-words), [messaging, section 11](protocol/messaging.md#11-backups) | `P/backup.rs`, `P/identity/backup_key.rs`, `crates/ws-ffi/src/phrase.rs`, `C/phrase.ts`, `C/messageBackup.ts`, `C/messageRestore.ts` | 1,100 + 1,700 | `cargo test -p ws-protocol -p ws-ffi`, `pnpm --filter @whitespace/crypto test backup phrase` |
| **5. Photos in messages** | A storage provider or the hub sees a private photo | [messaging, section 10](protocol/messaging.md#10-attachments) | `P/message/attachment.rs`, `C/messagePhotos.ts`, `M/media/src/routes/attachments.rs` | 100 + 600 | `cargo test -p ws-protocol -p ws-media` |
| **6. Reports of messages (franking)** | Somebody is blamed for a message they never sent, or a real one cannot be reported | [messaging, section 12](protocol/messaging.md#122-franking) | `P/franking.rs`, `bins/ws-api/src/franking_keys.rs` | 100 | `cargo test -p ws-protocol --test messaging_vectors`, `cargo test -p ws-api message_reports` |
| **7. Upload grants, leases and signed manifests** | Media is swapped, or a provider keeps or deletes what it should not | [storage](protocol/storage.md#6-encoding-and-signatures), sections 6 to 10 and 16 | `P/manifest.rs`, `P/grant.rs`, `P/lease.rs`, `P/derivation.rs`, `P/delist.rs` | 1,900 | `cargo test -p ws-protocol` |
| **8. The core in the clients:** WebAssembly on the web, a native library on phones | A key leaves the device, or a check that the core makes is lost on the way to the screen | [`packages/crypto`](../packages/crypto/README.md#keys-and-what-each-platform-protects) | `crates/ws-ffi`, `crates/ws-native`, `C/core.ts`, `C/account.ts`, `C/nativeModule.ts`, `apps/mobile/modules/vault` | 5,600 + 3,900 | `cargo test -p ws-ffi -p ws-native`, `pnpm --filter @whitespace/crypto test`, the same with `test:native` |

If one review cannot hold all of it: private messages need parts 0, 1, 3, 4, 5, 6 and 8 before they open, organisations part 2. Everybody who signs up relies on parts 0, 1, 7 and 8, and on the 24 words of part 4.

Our own rules in part 3, which no standard covers and where we expect mistakes first:

- a certificate that ties each MLS key to a device key ([5.2](protocol/messaging.md#52-the-mls-key-certificate));
- a leaf that is marked, not refused, when its device was blocked since ([5.3](protocol/messaging.md#53-the-mls-credential-and-the-leaf-extension));
- a group that replaces a broken one ([8.10](protocol/messaging.md#810-a-replacement-group));
- the hub reads the tree and refuses commits, but cannot sign one ([8.7](protocol/messaging.md#87-what-the-hub-checks-on-a-message)).

**To start:** [CONTRIBUTING.md](../CONTRIBUTING.md) says how to build and which tests need a database. The [test vectors](../crates/ws-protocol/tests/vectors/README.md) and eight [fuzz targets](../fuzz/README.md) are there to use. A stored [MLS group](../crates/ws-mls/tests/vectors/README.md) comes with a reader that shares no code with ours.

## What we want answered

1. Does the chain from root key to device key to MLS key to leaf hold against a hostile hub, also at the moment a device is blocked? Can a marked leaf still read or write more than [section 5.3](protocol/messaging.md#53-the-mls-credential-and-the-leaf-extension) says?
2. Can the hub, a founder or a former member use a [replacement group](protocol/messaging.md#810-a-replacement-group) to bring somebody in, or to leave somebody out unseen?
3. MLS signs with the empty FIPS 204 context, everything else with one of its own. Is that [separation](decisions/0002-mls.md#answers) enough, with a separate key for each?
4. The 24 words give the root key and, by BLAKE3 `derive_key`, the backup key. A device key gives the key that receives an organisation's shares. Are these derivations independent, and is one secret for several uses acceptable here?
5. Shares of an organisation's keys, the index of a backup and the account export are each sealed by ML-KEM-1024, `derive_key` and XChaCha20-Poly1305. Do they bind all they should? A share names [no sender](protocol/identity.md#204-key-share).
6. Does keyed BLAKE3 commit to one message when [the sender picks the key](protocol/messaging.md#122-franking)?
7. What happens to the MLS state of a device when an [old copy of its store](decisions/0002-mls.md#work-for-the-real-messaging-module) comes back? Can a message key or a nonce be used twice?
8. Are the versions we rely on fit to open with? If not, what has to be true first?

## What we rely on and did not write

[`Cargo.lock`](../Cargo.lock) has every version. The ones that matter here:

- **MLS:** `openmls` 0.10.0-rc.2 with `openmls_libcrux_crypto` 0.5.0-rc.2 and `hpke-rs` 0.8.2, for the suite `0x0022`.
- **ML-KEM and ML-DSA:** `libcrux-ml-kem` 0.0.13 and `libcrux-ml-dsa` 0.0.13. OpenMLS brings `libcrux-ml-dsa` 0.0.12 beside it, and libcrux for AES-256-GCM, HKDF and SHA-384.
- **The rest:** `chacha20poly1305` 0.11.0, `blake3` 1.8.9, `sha2` 0.11.3, `getrandom` 0.4.4, `zeroize` 1.9.2.
- **Between Rust and the clients:** `wasm-bindgen` 0.2.130, `uniffi` 0.31.0 and `@ubjs/react-native` 0.31.0-8.

## What we know and accept

- Whoever meets an account for the first time believes the hub about its root key, and nobody sees if the hub tells two people two things ([directory, 8.4](protocol/directory.md#84-what-pinning-protects-and-what-it-does-not)).
- The hub can hide that a device was blocked, hold messages back and decide who may change a group ([messaging, section 4](protocol/messaging.md#a-malicious-hub)). No check shows a fork ([8.8](protocol/messaging.md#88-forks)).
- libcrux has no independent audit and does not wipe what ML-DSA computes with, and nobody checked compiled code for constant time ([decision 0001](decisions/0001-crypto-library.md#gaps-we-accept)).
- OpenMLS is a release candidate, the suite is a draft, and no other library has it to test against, only our own reader of one stored group ([decision 0002](decisions/0002-mls.md#answers)).
- No rule says how often a device renews its leaf key ([messaging, section 17](protocol/messaging.md#17-open-questions), question 2).
- A key is in the memory of the process when it signs, and a hostile script in the app can use it ([`packages/crypto`](../packages/crypto/README.md#keys-and-what-each-platform-protects)). On the web the code is as trustworthy as the TLS that brings it ([the plan](PLAN.md#cryptography)).
- Whoever left an organisation still knows its keys. The hub keeps them out until the keys change ([decision 0007](decisions/0007-organisation-voice.md#rotation-loss-and-handover)).
- The hub's answers about an account, such as how far a deletion is, are not signed ([identity, section 18](protocol/identity.md#18-open-questions), question 5).
- The deletion of a message is described but not built, so it has no [test vector](protocol/messaging.md#16-test-vectors). Fuzzing does not reach what follows a signature in MLS ([decisions](../fuzz/README.md#decisions)), nor some records that the hub signs, such as those of posts, leases and derivations, which have property tests.

## What is out of scope

- The algorithms and the crates above, beyond how we call them.
- What travels in the same signed envelope but holds no key: posts, stories, comments and the terms of a collaboration.
- The servers, their network and backups, the storage programs beyond their checks of grants and leases, and everything about money.
- The admin app and the staff's keys, which use the same signed requests as part 1.
- Moderation by people, the law, and the review of code that is not written yet, such as [a key in the phone's own chip](PLAN.md#what-nobody-has-built-yet).
